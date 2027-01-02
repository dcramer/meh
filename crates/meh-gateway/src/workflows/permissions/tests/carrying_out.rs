use super::*;
use crate::{
    Core,
    shared::{access::Moving, permissions::one},
};
use meh_link::api::members::RemoveDevice;
use meh_proto::event::Archived;

type ChangesSummary = fn(&mut Summary);
type ChangesRow = fn(&mut Value);

#[tokio::test]
async fn every_state_survives_a_restart() {
    let mut office = Office::new();
    let id = office.asked("1", "Den").await;
    let waiting = office.shown(id);
    office.restarts();
    assert_eq!(office.shown(id), waiting);
    assert_eq!(
        office.listed().status.is,
        meh_proto::thread::State::NeedsYou
    );
    assert!(office.bell().is_some());
    office.says_yes(id);
    let approved = office.shown(id);
    let its = approved.as_ref().unwrap();
    assert_eq!(
        (&*its.title, &*its.says),
        ("Renaming gpu-2 to Den", "You allowed this")
    );
    office.restarts();
    assert_eq!(office.shown(id), approved);
    office.works();
    office.until(id, PermissionState::Done).await;
    assert_eq!(office.name(), "Den");

    let mut office = Office::new();
    let id = office.asked("1", "Den").await;
    office.says_no(id).unwrap();
    let declined = office.shown(id);
    office.restarts();
    assert_eq!(office.shown(id), declined);
    office.works();
    let (_, over) = office.hears_outcome().await;
    assert_eq!(over.outcome.end, PermissionEnd::Declined);
}

#[tokio::test]
async fn whats_done_before_a_restart_isnt_done_again() {
    let mut office = Office::that_works();
    let id = office.asked("1", "Den").await;
    office.is_off();
    office.says_yes(id);
    office.until(id, PermissionState::Done).await;
    office.renames("Shed");
    office.restarts();
    office.works();
    let (_, over) = office.hears_outcome().await;
    assert_eq!(over.outcome.end, PermissionEnd::Done);
    assert_eq!(office.name(), "Shed");
    assert_eq!(PREPARED.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn what_fails_asks_again_and_says_why() {
    let office = Office::that_works();
    let id = office.asked("1", "broken").await;
    office.says_yes(id);
    office.until_trouble(id).await;
    let shown = office.shown(id).unwrap();
    assert_eq!(shown.state, PermissionState::Waiting);
    assert_eq!(shown.trouble.as_deref(), Some("The disk is full."));
    assert!(office.bell().is_some(), "it needs you again");
    assert_eq!(office.name(), "gpu-2");
    office.says_yes(id);
    office.until_trouble(id).await;
    assert_eq!(PREPARED.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn what_changes_while_its_prepared_asks_again() {
    let office = Office::that_works();
    let id = office.asked("1", "slow").await;
    office.says_yes(id);
    office.until_prepared().await;
    office.tags("fast");
    MAY_PREPARE.add_permits(1);
    office.until_trouble(id).await;
    assert_eq!(office.name(), "gpu-2");
    assert_eq!(office.state(id), Some(PermissionState::Waiting));
}

#[tokio::test]
async fn whats_done_by_hand_while_its_prepared_counts_as_done() {
    let office = Office::that_works();
    let id = office.asked("1", "slow").await;
    office.says_yes(id);
    office.until_prepared().await;
    office.renames("slow");
    MAY_PREPARE.add_permits(1);
    office.until(id, PermissionState::Done).await;
}

#[tokio::test]
async fn whoever_said_yes_can_be_gone_when_its_done() {
    for goes in [true, false] {
        let office = Office::that_works();
        let id = office.asked("1", "slow").await;
        let before = PREPARED.load(Ordering::SeqCst);
        office.says_yes(id);
        office.until_prepared_after(before).await;
        let device = office.laptop;
        match goes {
            true => office.gateway.set(RemoveDevice { device }).unwrap(),
            false => office.edits(|state| {
                let its = state.devices.get_mut(&device).unwrap();
                its.suspended = Some(its.suspended_at(1));
            }),
        }
        MAY_PREPARE.add_permits(1);
        office.until(id, PermissionState::Done).await;
        assert_eq!(office.name(), "slow");
    }
}

#[tokio::test]
async fn a_move_leaves_it_for_the_next_gateway() {
    let mut office = Office::that_works();
    let id = office.asked("1", "slow").await;
    office.says_yes(id);
    office.until_prepared().await;
    let still = office.gateway.holds_what_cant_go_back();
    office.gateway.core().moves(Moving::To("desk".into()));
    MAY_PREPARE.add_permits(1);
    soon(still.stands()).await;
    assert_eq!(office.state(id), Some(PermissionState::Approved));
    assert_eq!(office.name(), "gpu-2");
    MAY_PREPARE.add_permits(1);
    office.restarts();
    office.works();
    office.until(id, PermissionState::Done).await;
    assert_eq!(office.name(), "slow");
}

#[tokio::test]
async fn nothing_is_done_while_an_update_can_be_taken_back() {
    let office = Office::that_works();
    let held = office.gateway.holds_what_cant_go_back();
    let id = office.asked("1", "Den").await;
    office.says_yes(id);
    meh_testing::comes_to_rest().await;
    assert_eq!(PREPARED.load(Ordering::SeqCst), 0);
    drop(held);
    office.until(id, PermissionState::Done).await;
}

#[tokio::test]
async fn its_still_done_once_its_thread_is_gone_and_leaves_nothing() {
    let office = Office::that_works();
    let id = office.asked("1", "slow").await;
    office.says_yes(id);
    office.until_prepared().await;
    let gone = Report::ThreadGone {
        thread: office.thread,
    };
    office.worker.reports(&office.gateway, gone);
    MAY_PREPARE.add_permits(1);
    let row = async || {
        let read = |core: &mut Core| core.view().read(|db| one(db, id));
        office.gateway.with(read).unwrap()
    };
    meh_testing::until(row, Option::is_none).await;
    assert_eq!(office.name(), "slow");
    assert_eq!(office.shown(id), None);
}

impl Office {
    async fn until_trouble(&self, id: PermissionId) {
        self.until_shown(id, |its| its.trouble.is_some()).await;
    }

    async fn until_prepared(&self) {
        self.until_prepared_after(0).await;
    }

    async fn until_prepared_after(&self, before: usize) {
        let prepared = async || PREPARED.load(Ordering::SeqCst);
        meh_testing::until(prepared, |its| *its > before).await;
    }
}

#[tokio::test]
async fn a_yes_counts_for_one_attempt() {
    let office = Office::that_works();
    let id = office.asked("1", "broken").await;
    let looked = office.question(id).unwrap();
    assert_eq!(office.yes_to(id, &looked).unwrap(), None);
    office.until_trouble(id).await;
    let changed = office.yes_to(id, &looked).unwrap().unwrap();
    assert_eq!(office.state(id), Some(PermissionState::Waiting));
    assert_eq!(PREPARED.load(Ordering::SeqCst), 1);
    assert_eq!(office.yes_to(id, &changed.now).unwrap(), None);
}

#[tokio::test]
async fn what_fails_once_its_thread_cant_ask_anymore_ends() {
    let ends: [(ChangesSummary, &str); 2] = [
        (|its| its.archived = Some(Archived::ByHand), "archived"),
        (|its| its.parent = Some(ThreadId::made_at(7)), "subthread"),
    ];
    for (change, why) in ends {
        let office = Office::that_works();
        let id = office.fails_after(|office| {
            let mut summary = its();
            summary.seq = 9;
            change(&mut summary);
            office.lists(office.thread, summary);
        });
        let id = id.await;
        office.until(id, PermissionState::Over).await;
        assert_eq!(office.bell(), None);
        let outcome = office.asks("1", "Den").await.unwrap().outcome.unwrap();
        assert!(outcome.note.contains(why), "{outcome:?}");
    }
}

#[tokio::test]
async fn what_fails_once_its_thread_is_gone_leaves_nothing() {
    let office = Office::that_works();
    let gone = |office: &Office| {
        let thread = office.thread;
        office
            .worker
            .reports(&office.gateway, Report::ThreadGone { thread });
    };
    let id = office.fails_after(gone).await;
    let row = async || {
        let read = |core: &mut Core| core.view().read(|db| one(db, id));
        office.gateway.with(read).unwrap()
    };
    meh_testing::until(row, Option::is_none).await;
    assert_eq!(office.shown(id), None);
    let rows = office.gateway.with(|core| {
        core.view().read(|db| {
            let all = "SELECT count(*) FROM notifications";
            Ok(db.query_row(all, [], |row| row.get::<_, i64>(0))?)
        })
    });
    assert_eq!(rows.unwrap(), 0);
}

#[tokio::test]
async fn a_newer_version_can_give_an_action_more_values() {
    let mut office = Office::that_works();
    let id = office.asked("1", "Den").await;
    office.changes_row(id, |row| {
        assert!(
            row["values"]
                .as_object_mut()
                .unwrap()
                .remove("is_loud")
                .is_some()
        );
    });
    office.restarts();
    office.works();
    office.says_yes(id);
    office.until(id, PermissionState::Done).await;
    assert_eq!(office.name(), "Den");
}

#[tokio::test]
async fn a_request_this_version_cant_read_is_kept_and_nothing_goes_around_it() {
    let newer: [(&str, ChangesRow); 3] = [
        ("its values", |row| row["values"] = json!({"machine": 1})),
        ("how far it is", |row| {
            row["progress"] = json!({"is": "finishing", "on": []});
        }),
        ("everything", |row| *row = json!("moon")),
    ];
    for (what, change) in newer {
        let mut office = Office::new();
        let id = office.asked("1", "Den").await;
        office.says_yes(id);
        office.changes_row(id, change);
        office.restarts();
        office.works();
        let shown = office.shown(id).unwrap();
        assert_eq!(shown.state, PermissionState::Unknown, "{what}");
        assert_eq!(shown.says, "This needs a newer meh on your gateway.");
        assert!(!shown.title.contains("Renaming"), "{shown:?}");
        let again = office.asks("1", "Den").await.unwrap();
        assert_eq!((again.permission, &again.outcome), (Some(id), &None));
        assert!(again.for_the_agent.contains("newer meh"), "{again:?}");
        let why = office.asks("2", "Shed").await.unwrap_err();
        assert!(why.contains("newer meh"), "{why}");
        let looked = PermissionQuestion {
            question: Question::default(),
            hash: String::new(),
            format: FORMAT,
        };
        assert!(office.question(id).is_err());
        assert!(office.yes_to(id, &looked).is_err());
        assert!(office.says_no(id).is_err());
        meh_testing::comes_to_rest().await;
        assert_eq!(office.name(), "gpu-2");
        assert_eq!(office.shown(id), Some(shown), "{what} stays");
        office.restarts();
        assert!(office.shown(id).is_some());
    }
}

#[tokio::test]
async fn an_unreadable_waiting_request_is_not_mutated_by_messages_but_can_be_declined() {
    let newer: [(&str, ChangesRow); 2] = [
        ("unknown action", |row| {
            row["action"] = json!("future_action")
        }),
        ("unknown values", |row| {
            row["values"] = json!({"machine": 1})
        }),
    ];
    for (what, change) in newer {
        let mut office = Office::new();
        let id = office.asked("1", "Den").await;
        office.changes_row(id, change);
        let raw = |office: &Office| -> String {
            office
                .gateway
                .with(|core| {
                    core.view().read(|db| {
                        Ok(db.query_row(
                            "SELECT request FROM permissions WHERE id = ?1",
                            [id.to_string()],
                            |row| row.get(0),
                        )?)
                    })
                })
                .unwrap()
        };
        let before_raw = raw(&office);
        office.restarts();
        office.works();
        let shown = office.shown(id).unwrap();
        assert_eq!(shown.state, PermissionState::Unknown, "{what}");
        assert_eq!(shown.says, "This needs a newer meh on your gateway.");

        let msg = meh_proto::id::MessageId::made_at(42);
        office
            .gateway
            .with(|core| crate::workflows::permissions::message_arrives(core, office.thread, msg))
            .unwrap();
        office
            .gateway
            .with(|core| {
                crate::workflows::permissions::message_is_delivered(core, office.thread, msg)
            })
            .unwrap();

        assert_eq!(raw(&office), before_raw, "{what} row bytes stayed intact");
        assert_eq!(
            office.shown(id),
            Some(shown),
            "{what} stayed Unknown after a message"
        );

        office.says_no(id).unwrap();
        assert_eq!(
            office.shown(id).map(|its| its.state),
            Some(PermissionState::Declined),
            "{what} can still be declined"
        );
    }
}

#[tokio::test]
async fn a_damaged_request_is_over_and_blocks_nothing() {
    let mut office = Office::new();
    let id = office.asked("1", "Den").await;
    let rows = |sql: &'static str| {
        let save = |step: &mut Step| {
            Ok(step
                .tx()
                .execute(sql, [])
                .map_err(crate::StoreError::from)?)
        };
        let changed = office
            .gateway
            .with(|core| core.save(While::ItsTheGateway, Keep::ForSure, save));
        assert_eq!(changed.unwrap(), 1);
    };
    rows("UPDATE permissions SET request = '{\"id\": '");
    office.restarts();
    office.works();
    let (order, over) = office.hears_outcome().await;
    assert_eq!(
        (over.permission, over.outcome.end),
        (id, PermissionEnd::Over)
    );
    assert!(over.outcome.for_the_agent.contains("can no longer read it"));
    office.has_noted(order, true);
    office.until(id, None).await;
    assert_eq!(office.name(), "gpu-2");
    let next = office.asked("2", "Shed").await;
    assert_eq!(office.state(next), Some(PermissionState::Waiting));
}

impl Office {
    async fn fails_after(&self, change: impl FnOnce(&Self)) -> PermissionId {
        let id = self.asked("1", "fragile").await;
        let before = PREPARED.load(Ordering::SeqCst);
        self.says_yes(id);
        self.until_prepared_after(before).await;
        change(self);
        MAY_PREPARE.add_permits(1);
        id
    }
}
