use super::*;
use crate::gateway::together::threads::{pin_thread, send_paused};
use meh_link::api::threads::{PinThread, SendPaused};
use std::cell::Cell;

static EDIT: LazyLock<EditId> = LazyLock::new(|| EditId::made_at(12));

impl Home {
    fn edits(&self, words: &str) -> impl Future<Output = Result<()>> + Send + use<> {
        let asked = EditMessage {
            thread: self.start.id,
            message: *WRITTEN,
            content: vec![Block::text(words)],
            edit: Some(*EDIT),
        };
        edit_message(self.gateway.clone(), self.someone(), asked)
    }

    fn held(&self) -> Vec<String> {
        let index = self.gateway.index();
        let its = index.held_messages.get(&self.start.id).into_iter();
        let its = its.flatten().flat_map(|its| its.content.clone());
        its.map(|block| match block {
            Block::Text { text, .. } => text,
            other => panic!("{other:?}"),
        })
        .collect()
    }
}

#[tokio::test]
async fn each_change_to_a_message_that_waits_is_one_save_and_there_after_a_restart() {
    let home = Home::new();
    home.lists();
    home.is_off();
    let (gateway, thread, message) = (&home.gateway, home.start.id, *WRITTEN);
    let edit = *EDIT;
    let is_one_save = |does: &dyn Fn() -> Result<()>| {
        assert!(home.bench.refused_at_each_write(does) > 0);
    };
    is_one_save(&|| at_once(home.writes(None)));
    is_one_save(&|| {
        let asked = BeginEdit {
            thread,
            message,
            edit,
        };
        at_once(begin_edit(gateway.clone(), home.someone(), asked))
    });
    is_one_save(&|| {
        let asked = LeaveEdit {
            thread,
            message,
            edit,
        };
        at_once(leave_edit(gateway.clone(), home.someone(), asked))
    });
    is_one_save(&|| at_once(home.edits("Better")));
    assert_eq!(home.held(), ["Better"]);
    is_one_save(&|| {
        let asked = SendPaused { thread, message };
        at_once(send_paused(gateway.clone(), home.someone(), asked))
    });
    is_one_save(&|| {
        let asked = RemoveMessage { thread, message };
        at_once(remove_message(gateway.clone(), home.someone(), asked))
    });
    assert!(home.held().is_empty());
}

#[tokio::test]
async fn a_device_that_takes_a_thread_over_hears_all_that_waits_for_it() {
    for is_removed in [false, true] {
        let mut home = Home::new();
        home.works();
        let thread = home.start.id;
        home.lists_as(Some(5));
        let mut its = home.its();
        its.unread = Some(5);
        home.has(&home.far, &[(thread, its)]);
        home.is_off();
        let asked = PinThread {
            thread,
            pinned: true,
        };
        pin_thread(home.gateway.clone(), home.someone(), asked)
            .await
            .unwrap();
        home.reads(5).unwrap();
        home.writes(None).await.unwrap();
        if is_removed {
            let near = home.near.id;
            let removed = home.bench.edits(|state| drop(state.devices.remove(&near)));
            removed.unwrap();
        } else {
            home.comes_back_with(&[]);
        }
        assert_eq!(home.listed().worker, home.far.id);
        let left = Cell::new(3);
        let is_the_last = |what: &What| {
            let is_one = is_told(ThreadCommand::Pin { pinned: true })(what)
                || is_told(ThreadCommand::Read { upto: 5 })(what)
                || message(*WRITTEN)(what);
            left.set(left.get() - usize::from(is_one));
            left.get() == 0
        };
        home.far.is_asked(is_the_last).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_its_device_may_have_got_waits_for_it_and_goes_again() {
    let mut home = Home::new();
    home.lists();
    home.works();
    let writing = tokio::spawn(home.writes(None));
    home.near.is_asked(message(*WRITTEN)).await;
    home.is_off();
    writing.await.unwrap().unwrap();
    assert_eq!(home.held(), ["Look again"]);
    home.comes_back_with(&[(home.start.id, home.its())]);
    let order = home.near.is_asked(message(*WRITTEN)).await;
    home.near.answers(&home.gateway, order, &None::<Value>);
    let held = async || home.held();
    meh_testing::until(held, Vec::is_empty).await;
}

#[tokio::test(start_paused = true)]
async fn a_message_isnt_kept_for_a_device_that_would_get_it_twice() {
    let mut home = Home::new();
    home.is_not_updated();
    let writing = tokio::spawn(home.writes(None));
    home.near.is_asked(message(*WRITTEN)).await;
    home.is_off();
    let lost = writing.await.unwrap().unwrap_err();
    assert!(matches!(lost, GatewayError::CutOff(_)), "{lost}");
    assert!(home.held().is_empty());
}
