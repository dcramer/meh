use super::*;
use crate::gateway::together::threads::{pin_thread, send_paused};
use crate::gateway::{Keep, While, components::threads};
use meh_link::api::{
    members::ReplaceDevice,
    threads::{PinThread, SendPaused},
};
use std::cell::Cell;

static EDIT: LazyLock<EditId> = LazyLock::new(|| EditId::made_at(12));

fn with_words(words: &str, edit: Option<EditId>) -> ThreadCommand {
    ThreadCommand::Edit {
        message: *WRITTEN,
        content: vec![Block::text(words)],
        edit,
    }
}

impl Home {
    async fn may_have_what_was_written(&mut self, is_delivered: bool) {
        self.lists();
        self.works();
        if is_delivered {
            self.is_off();
            self.writes(None).await.unwrap();
            self.comes_back_with(&[(self.start.id, self.its())]);
            self.near.is_asked(message(*WRITTEN)).await;
            self.is_off();
        } else {
            let writing = tokio::spawn(self.writes(None));
            self.near.is_asked(message(*WRITTEN)).await;
            self.is_off();
            writing.await.unwrap().unwrap();
        }
        assert_eq!(self.held(), ["Look again"]);
    }

    fn is_too_late_for(&self, order: u64) {
        let result = Err(Failure::new(FailureKind::Taken, "it's taken"));
        let report = Report::Answer { order, result };
        self.near.reports(&self.gateway, report);
    }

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
async fn what_you_change_while_a_message_is_delivered_goes_after_it() {
    for removes in [false, true] {
        let mut home = Home::new();
        home.lists();
        home.works();
        home.is_off();
        home.writes(None).await.unwrap();
        home.comes_back_with(&[(home.start.id, home.its())]);
        let delivering = home.near.is_asked(message(*WRITTEN)).await;
        let (changing, command) = match removes {
            true => (
                home.removes(*WRITTEN),
                ThreadCommand::Remove { message: *WRITTEN },
            ),
            false => (
                tokio::spawn(home.edits("Better")),
                with_words("Better", Some(*EDIT)),
            ),
        };
        meh_testing::comes_to_rest().await;
        home.near.answers(&home.gateway, delivering, &None::<Value>);
        let changes = home.near.is_asked(is_told(command)).await;
        home.near.answers(&home.gateway, changes, &None::<Value>);
        soon(changing).await.unwrap().unwrap();
        assert!(home.held().is_empty());
    }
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

#[tokio::test(start_paused = true)]
async fn new_words_for_a_message_its_device_may_have_reach_it() {
    for is_delivered in [false, true] {
        let mut home = Home::new();
        home.may_have_what_was_written(is_delivered).await;
        home.edits("Better").await.unwrap();
        home.comes_back_with(&[(home.start.id, home.its())]);
        let again = home.near.is_asked(message(*WRITTEN)).await;
        home.near.answers(&home.gateway, again, &None::<Value>);
        let edit = home.near.is_asked(is_told(with_words("Better", None)));
        let edit = edit.await;
        assert_eq!(home.held(), ["Better"], "it isn't there with these words");
        home.near.answers(&home.gateway, edit, &None::<Value>);
        meh_testing::until(async || home.held(), Vec::is_empty).await;
    }
}

#[tokio::test(start_paused = true)]
async fn new_words_that_come_too_late_are_kept_and_said_to_be() {
    let mut home = Home::new();
    home.may_have_what_was_written(false).await;
    home.edits("Better").await.unwrap();
    home.comes_back_with(&[(home.start.id, home.its())]);
    let again = home.near.is_asked(message(*WRITTEN)).await;
    home.near.answers(&home.gateway, again, &None::<Value>);
    let edit = home.near.is_asked(is_told(with_words("Better", None)));
    let edit = edit.await;
    home.is_too_late_for(edit);
    let why_not = async || {
        let index = home.gateway.index();
        index.held_messages[&home.start.id][0].not_sent.clone()
    };
    let why = meh_testing::until(why_not, Option::is_some).await;
    assert_eq!(why.as_deref(), Some("It got this before you changed it."));
    assert_eq!(home.held(), ["Better"]);
}

#[tokio::test(start_paused = true)]
async fn a_message_its_device_may_have_is_removed_there_too() {
    for is_delivered in [false, true] {
        let mut home = Home::new();
        home.may_have_what_was_written(is_delivered).await;
        home.removes(*WRITTEN).await.unwrap().unwrap();
        assert!(home.held().is_empty());
        home.comes_back_with(&[(home.start.id, home.its())]);
        let remove = is_told(ThreadCommand::Remove { message: *WRITTEN });
        let order = home.near.is_asked(remove).await;
        home.is_too_late_for(order);
        let owed = async || {
            let on = home.near.id;
            home.gateway
                .with(|core| threads::changes_on(&core.view(), on))
        };
        meh_testing::until(owed, Vec::is_empty).await;
    }
}

#[tokio::test]
async fn a_device_that_restarts_gets_what_waits_once_its_back() {
    let mut home = Home::new();
    home.is_not_updated();
    home.works();
    home.is_off();
    home.writes(None).await.unwrap();
    let next = MessageId::made_at(5);
    let asked = SendMessage {
        thread: home.start.id,
        id: next,
        content: vec![Block::text("And this")],
        seen: None,
    };
    let sent = send_message(home.gateway.clone(), home.someone(), asked);
    sent.await.unwrap();
    home.comes_back_with(&[(home.start.id, home.its())]);
    let first = home.near.is_asked(message(*WRITTEN)).await;
    let is_up = home.gateway.index().workers[&home.near.id].clone();
    let mut info = is_up.clone();
    info.update.is_restarting = true;
    home.near.reports(&home.gateway, Report::Info { info });
    home.near.answers(&home.gateway, first, &None::<Value>);
    meh_testing::comes_to_rest().await;
    assert_eq!(home.held(), ["And this"]);
    assert!(home.near.wasnt_asked(message(next)), "it's about to go");
    home.is_off();
    home.near.comes_back(&home.gateway);
    let hello = Report::Hello {
        info: is_up,
        threads: [(home.start.id, (home.start.project, home.its()))].into(),
        projects: Default::default(),
        profiles: Default::default(),
    };
    home.near.reports(&home.gateway, hello);
    home.near.is_asked(message(next)).await;
}

#[tokio::test(start_paused = true)]
async fn a_message_thats_kept_after_a_try_is_logged_once() {
    for is_older in [false, true] {
        let mut home = Home::new();
        if is_older {
            home.is_not_updated();
        } else {
            home.lists();
        }
        let writing = tokio::spawn(home.writes(Some(4)));
        if is_older {
            let order = home.near.is_asked(is_reading).await;
            let page = [Event {
                seq: 5,
                at_ms: 1,
                kind: EventKind::Restored,
            }];
            home.near.answers(&home.gateway, order, &page);
        } else {
            home.near.is_asked(message(*WRITTEN)).await;
        }
        home.is_off();
        writing.await.unwrap().unwrap();
        assert_eq!(home.held(), ["Look again"]);
        let audited = home.bench.audited();
        let sent = audited.iter().filter(|it| it.contains("sent a message"));
        assert_eq!(sent.count(), 1, "{audited:?}");
    }
}

#[tokio::test]
async fn a_device_that_replaces_another_hears_what_waits_for_it() {
    let mut home = Home::new();
    home.lists();
    home.works();
    home.is_off();
    home.writes(None).await.unwrap();
    let asked = ReplaceDevice {
        device: home.far.id,
        old: home.near.id,
    };
    let replaced = home.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.replace(&asked)
        })
    });
    replaced.unwrap();
    assert_eq!(home.listed().worker, home.far.id);
    home.far.is_asked(message(*WRITTEN)).await;
}
