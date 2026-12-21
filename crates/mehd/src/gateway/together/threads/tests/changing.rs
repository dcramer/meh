use super::*;
use crate::gateway::{
    Core,
    together::threads::{choose_model, mark_unread, pin_thread, rename_thread},
};
use meh_link::api::threads::{ChooseModel, PinThread, RenameThread};

fn model(model: &str) -> ModelChoice {
    ModelChoice {
        model: model.into(),
        effort: None,
    }
}

impl Home {
    fn pins(&self, pinned: bool) -> impl Future<Output = Result<()>> + Send + use<> {
        let thread = self.start.id;
        let asked = PinThread { thread, pinned };
        pin_thread(self.gateway.clone(), self.someone(), asked)
    }

    fn renames(&self, title: &str) -> impl Future<Output = Result<()>> + Send + use<> {
        let (thread, title) = (self.start.id, title.into());
        let asked = RenameThread {
            thread,
            title,
            was: None,
        };
        rename_thread(self.gateway.clone(), self.someone(), asked)
    }

    fn chooses(&self, its: &str) -> impl Future<Output = Result<()>> + Send + use<> {
        let (thread, choice) = (self.start.id, model(its));
        let asked = ChooseModel {
            thread,
            choice,
            was: None,
        };
        choose_model(self.gateway.clone(), self.someone(), asked)
    }

    fn marks_unread(&self) -> impl Future<Output = Result<()>> + Send + use<> {
        let thread = self.start.id;
        let asked = MarkUnread { thread };
        mark_unread(self.gateway.clone(), self.someone(), asked)
    }

    fn still_owed(&self) -> usize {
        let on = self.near.id;
        let owed = |core: &mut Core| threads::changes_on(&core.view(), on).len();
        self.gateway.with(owed)
    }

    fn is_as_changed(&self) -> bool {
        let its = self.listed().summary;
        its.pinned
            && its.title == "Mine"
            && its.choice == model("other")
            && its.unread.is_some()
            && self.gateway.index().notifications.unread.len() == 1
    }
}

#[tokio::test]
async fn what_you_change_while_its_device_is_off_shows_at_once_and_it_hears_so() {
    let mut home = Home::new();
    home.lists_as(Some(1));
    home.reads(1).unwrap();
    home.lists();
    home.is_off();
    at_once(home.pins(true)).unwrap();
    at_once(home.renames(" Yours ")).unwrap();
    at_once(home.renames(" Mine ")).unwrap();
    at_once(home.chooses("other")).unwrap();
    assert!(
        home.bench
            .refused_at_each_write(|| at_once(home.marks_unread()))
            > 2
    );
    assert!(home.is_as_changed(), "{:?}", home.listed());

    home.restarts();
    home.works();
    assert!(home.is_as_changed());
    let mut went_on = home.its();
    went_on.last_active_ms = u64::MAX;
    home.comes_back_with(&[(home.start.id, went_on)]);
    assert!(home.is_as_changed());
    assert_eq!(home.listed().summary.last_active_ms, u64::MAX);
    let (title, choice) = (" Mine ".into(), model("other"));
    for command in [
        ThreadCommand::Pin { pinned: true },
        ThreadCommand::Rename { title },
        ThreadCommand::Choose { choice },
        ThreadCommand::Unread,
    ] {
        let order = home.near.is_asked(is_told(command)).await;
        home.near.answers(&home.gateway, order, &Value::Null);
    }
    meh_testing::until(async || home.still_owed(), |owed| *owed == 0).await;
    home.lists();
    assert!(!home.listed().summary.pinned, "its device did it, and says");
}

#[tokio::test]
async fn a_change_its_device_may_have_heard_goes_again_and_the_last_one_wins() {
    let mut home = Home::new();
    home.lists();
    home.works();
    let pinning = tokio::spawn(home.pins(true));
    let pin = |pinned| is_told(ThreadCommand::Pin { pinned });
    home.near.is_asked(pin(true)).await;
    home.is_off();
    soon(pinning).await.unwrap().unwrap();
    assert!(home.listed().summary.pinned);
    home.comes_back_with(&[(home.start.id, home.its())]);
    let first = home.near.is_asked(pin(true)).await;

    let unpinning = tokio::spawn(home.pins(false));
    let last = home.near.is_asked(pin(false)).await;
    home.near.answers(&home.gateway, first, &Value::Null);
    assert!(!home.listed().summary.pinned);
    home.near.answers(&home.gateway, last, &Value::Null);
    soon(unpinning).await.unwrap().unwrap();
    assert_eq!(home.still_owed(), 0);
}

#[tokio::test]
async fn a_message_waits_for_the_model_you_chose_before_it() {
    let mut home = Home::new();
    home.lists();
    home.works();
    home.is_off();
    home.chooses("other").await.unwrap();
    home.writes(None).await.unwrap();
    home.comes_back_with(&[(home.start.id, home.its())]);
    let is_choosing = |what: &What| {
        assert!(!message(*WRITTEN)(what), "it went to the model before");
        let choice = model("other");
        is_told(ThreadCommand::Choose { choice })(what)
    };
    let order = home.near.is_asked(is_choosing).await;
    home.near.answers(&home.gateway, order, &Value::Null);
    home.near.is_asked(message(*WRITTEN)).await;
}

#[tokio::test]
async fn what_you_read_or_archive_isnt_marked_unread_later() {
    for is_read in [true, false] {
        let mut home = Home::new();
        home.lists();
        home.works();
        home.is_off();
        home.marks_unread().await.unwrap();
        let seq = home.unread().unwrap();
        if is_read {
            home.reads(seq).unwrap();
            assert_eq!(home.unread(), None);
            assert_eq!(home.still_owed(), 0);
        }
        home.pins(true).await.unwrap();
        let mut its = home.its();
        its.archived = (!is_read).then_some(Archived::ByHand);
        home.comes_back_with(&[(home.start.id, its)]);
        let is_pinning = |what: &What| {
            assert!(!is_told(ThreadCommand::Unread)(what));
            is_told(ThreadCommand::Pin { pinned: true })(what)
        };
        home.near.is_asked(is_pinning).await;
        assert_eq!(home.unread(), None);
    }
}

#[tokio::test]
async fn a_thread_cant_be_called_nothing() {
    let home = Home::new();
    home.lists();
    home.is_off();
    home.renames("  ").await.unwrap_err();
    assert_eq!(home.still_owed(), 0);
}

#[tokio::test]
async fn a_change_that_waited_doesnt_undo_a_newer_one() {
    let home = Home::new();
    home.lists_as(Some(1));
    home.lists();
    home.is_off();
    at_once(home.renames("Theirs")).unwrap();
    at_once(home.chooses("theirs")).unwrap();
    let renames = |was: &str, title: &str| {
        let asked = RenameThread {
            thread: home.start.id,
            title: title.into(),
            was: Some(was.into()),
        };
        at_once(rename_thread(home.gateway.clone(), home.someone(), asked))
    };
    let chooses = |was: &str, its: &str| {
        let asked = ChooseModel {
            thread: home.start.id,
            choice: model(its),
            was: Some(model(was)),
        };
        at_once(choose_model(home.gateway.clone(), home.someone(), asked))
    };
    let why = renames("Before", "Mine").unwrap_err().to_string();
    assert_eq!(why, "it was renamed since");
    let why = chooses("before", "mine").unwrap_err().to_string();
    assert_eq!(why, "it was given another model since");
    renames("Before", "Theirs").expect("it has that name already");
    renames("Theirs", "Mine").expect("nobody else changed it");
    chooses("theirs", "mine").expect("nobody else changed it");
    let its = home.listed().summary;
    assert_eq!((&*its.title, its.choice), ("Mine", model("mine")));
}
