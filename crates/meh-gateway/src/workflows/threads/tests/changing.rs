use super::*;
use crate::{
    Core, Keep, While,
    workflows::threads::{
        cancel_wait, choose_model, clear_goal, dismiss_question, dont_resume, edit_goal, keep_note,
        mark_unread, pin_thread, rename_thread, resume_goal, sending::can_run_goal_command,
        start_thread, suggest_title,
    },
};
use meh_link::api::{
    WorkerCommand,
    extensions::SetupNote,
    threads::{
        CancelWait, ChooseModel, ClearGoal, DismissQuestion, DontResume, EditGoal, KeepNote,
        PinThread, RenameThread, ResumeGoal, SuggestTitle, SuggestedTitle,
    },
};
use meh_proto::{
    event::{Awaited, Wait},
    goal::{Goal, StuckBy},
    hlc::Stamp,
    id::{MessageId, QuestionId, WaitId},
};
use meh_testing::PatchSummary as _;

fn model(model: &str) -> ModelChoice {
    ModelChoice {
        model: model.into(),
        effort: None,
    }
}

fn wait(at: u64) -> WaitId {
    format!("{at:026}").parse().unwrap()
}

impl Home {
    fn pins(&self, pinned: bool) -> impl Future<Output = Result<()>> + Send + use<> {
        let thread = self.start.id;
        let asked = PinThread { thread, pinned };
        pin_thread(self.gateway.clone(), self.someone(), asked)
    }

    pub(super) fn renames(&self, title: &str) -> impl Future<Output = Result<()>> + Send + use<> {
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

    fn waits_and_is_paused(&self) -> Summary {
        let waiting = [1, 2].map(|at| {
            EventKind::Waiting(Wait {
                id: wait(at),
                what: Awaited::Checks { pr: None },
                text: "checks on #482".into(),
                until_ms: 1,
                has_deadline: false,
                is_automatic: false,
                auto_track: Default::default(),
            })
        });
        let paused = EventKind::Paused {
            window: "5h".into(),
            until_ms: 7,
            auto_resume: true,
            tries_again: false,
            cut_off: None,
        };
        let mut its = self.its();
        for kind in waiting.into_iter().chain([paused]) {
            let (seq, at_ms) = (its.seq + 1, 1);
            its.apply(&Event { seq, at_ms, kind }).unwrap();
        }
        its
    }

    fn cancels(&self, at: u64) -> impl Future<Output = Result<()>> + Send + use<> {
        let (thread, wait) = (self.start.id, wait(at));
        cancel_wait(
            self.gateway.clone(),
            self.someone(),
            CancelWait { thread, wait },
        )
    }

    fn says_not_to_resume(&self) -> impl Future<Output = Result<()>> + Send + use<> {
        let (thread, until_ms) = (self.start.id, None);
        let asked = DontResume { thread, until_ms };
        dont_resume(self.gateway.clone(), self.someone(), asked)
    }

    fn notes(&self, by: &str, note: Value) -> impl Future<Output = Result<()>> + Send + use<> {
        let (thread, by) = (self.start.id, by.to_owned());
        let asked = KeepNote { thread, by, note };
        keep_note(self.gateway.clone(), self.someone(), asked)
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
async fn a_wait_a_pause_and_a_note_change_while_the_device_is_off() {
    let mut home = Home::new();
    let its = [(home.start.id, home.waits_and_is_paused())];
    home.has(&home.near, &its);
    home.is_off();
    for at in [1, 2, 1] {
        at_once(home.cancels(at)).unwrap();
    }
    at_once(home.says_not_to_resume()).unwrap();
    at_once(home.notes("acme", json!(1))).unwrap();
    at_once(home.notes("other", json!(2))).unwrap();
    at_once(home.notes("acme", json!(3))).unwrap();
    let too_long = at_once(home.notes("acme", json!("x".repeat(2000))));
    assert!(too_long.is_err());
    let is_as_changed = |home: &Home| {
        let its = home.listed().summary;
        assert_eq!(its.waits, []);
        assert!(!its.pause().unwrap().goes_on);
        assert_eq!(
            its.notes,
            [("acme".into(), json!(3)), ("other".into(), json!(2))].into()
        );
    };
    is_as_changed(&home);

    home.restarts();
    home.works();
    home.comes_back_with(&its);
    is_as_changed(&home);
    let [first, second] = [1, 2].map(wait);
    let note = |by: &str, note| ThreadCommand::Note {
        by: by.into(),
        note,
    };
    for command in [
        ThreadCommand::CancelWait { wait: first },
        ThreadCommand::CancelWait { wait: second },
        ThreadCommand::DontResume { until_ms: Some(7) },
        note("other", json!(2)),
        note("acme", json!(3)),
    ] {
        let order = home.near.is_asked(is_told(command)).await;
        home.near.answers(&home.gateway, order, &Value::Null);
    }
    meh_testing::until(async || home.still_owed(), |owed| *owed == 0).await;
}

#[tokio::test]
async fn a_message_waits_until_its_thread_was_told_not_to_resume() {
    let mut home = Home::new();
    let its = [(home.start.id, home.waits_and_is_paused())];
    home.has(&home.near, &its);
    home.works();
    home.is_off();
    at_once(home.cancels(1)).unwrap();
    at_once(home.says_not_to_resume()).unwrap();
    soon(home.writes(None)).await.unwrap();
    home.comes_back_with(&its);
    for command in [
        ThreadCommand::CancelWait { wait: wait(1) },
        ThreadCommand::DontResume { until_ms: Some(7) },
    ] {
        let order = home.near.is_asked(is_told(command)).await;
        meh_testing::comes_to_rest().await;
        assert!(home.near.wasnt_asked(message(*WRITTEN)));
        home.near.answers(&home.gateway, order, &Value::Null);
    }
    home.near
        .is_asked(is_told(say(*WRITTEN, Some(its[0].1.seq))))
        .await;
}

#[tokio::test]
async fn a_question_dismissed_while_its_device_is_off_is_gone_at_once_and_told_before_a_message() {
    let mut home = Home::new();
    let question = QuestionId::made_at(5);
    let mut asks = home.its();
    let kind = EventKind::Asked {
        id: question,
        question: "Which?".into(),
        choices: vec![],
        pick: None,
        blocks: false,
        offer: None,
    };
    let (seq, at_ms) = (asks.seq + 1, 1);
    asks.apply(&Event { seq, at_ms, kind }).unwrap();
    let its = [(home.start.id, asks)];
    home.has(&home.near, &its);
    home.works();
    home.is_off();
    let thread = home.start.id;
    let asked = DismissQuestion { thread, question };
    let dismissed = dismiss_question(home.gateway.clone(), home.someone(), asked);
    at_once(dismissed).unwrap();
    assert_eq!(home.listed().summary.question, None);
    soon(home.writes(None)).await.unwrap();
    home.comes_back_with(&its);
    assert_eq!(
        home.listed().summary.question,
        None,
        "its device doesn't know"
    );
    let command = ThreadCommand::DismissQuestion { question };
    let order = home.near.is_asked(is_told(command)).await;
    meh_testing::comes_to_rest().await;
    assert!(home.near.wasnt_asked(message(*WRITTEN)));
    home.near.answers(&home.gateway, order, &Value::Null);
    home.near
        .is_asked(is_told(say(*WRITTEN, Some(its[0].1.seq))))
        .await;
}

#[tokio::test]
async fn a_goal_changed_and_cleared_while_its_device_is_off_is_only_cleared_before_a_message() {
    let mut home = Home::new();
    let thread = home.start.id;
    let [goal, older] = [5, 4].map(MessageId::made_at);
    let mut stuck = home.its();
    for kind in [
        EventKind::GoalSet {
            id: goal,
            text: "Tests pass".into(),
        },
        EventKind::GoalStuck {
            id: goal,
            why: StuckBy::Blocked,
            note: "It needs a key.".into(),
        },
    ] {
        let (seq, at_ms) = (stuck.seq + 1, 1);
        stuck.apply(&Event { seq, at_ms, kind }).unwrap();
    }
    let its = [(thread, stuck)];
    home.has(&home.near, &its);
    home.works();
    home.is_off();
    let edits = |text: &str| {
        let text = text.into();
        let asked = EditGoal { thread, goal, text };
        at_once(edit_goal(home.gateway.clone(), home.someone(), asked))
    };
    let clears = |goal| {
        let asked = ClearGoal { thread, goal };
        at_once(clear_goal(home.gateway.clone(), home.someone(), asked))
    };
    let shown = || home.listed().summary.goal;
    edits(&"x".repeat(Goal::LONGEST + 1)).unwrap_err();
    let asked = ResumeGoal { thread, goal };
    at_once(resume_goal(home.gateway.clone(), home.someone(), asked)).unwrap();
    edits("All tests pass").unwrap();
    let now = shown().unwrap();
    assert_eq!((&*now.text, now.stuck), ("All tests pass", None));
    clears(older).unwrap();
    assert!(shown().is_some(), "a late clear is for the goal it names");
    clears(goal).unwrap();
    assert_eq!(shown(), None);
    soon(home.writes(None)).await.unwrap();
    home.comes_back_with(&its);
    assert_eq!(home.listed().summary.goal, None, "its device doesn't know");
    let order = home
        .near
        .is_asked(is_told(ThreadCommand::ClearGoal { goal }))
        .await;
    let is_other = |what: &GatewayRequest| matches!(what, GatewayRequest::Thread(its) if matches!(its.command, ThreadRequest::ThreadCommand(ThreadCommand::Send { .. } | ThreadCommand::EditGoal { .. } | ThreadCommand::ResumeGoal { .. })));
    meh_testing::comes_to_rest().await;
    assert!(home.near.wasnt_asked(is_other));
    home.near.answers(&home.gateway, order, &Value::Null);
    home.near
        .is_asked(is_told(say(*WRITTEN, Some(its[0].1.seq))))
        .await;
}

#[tokio::test]
async fn a_device_that_keeps_no_goals_never_gets_the_command() {
    let mut home = Home::new();
    home.is_older = true;
    home.says_hello(&home.near, true);
    home.has(&home.near, &[(home.start.id, home.its())]);
    home.works();
    let says = |text: &str| {
        let asked = SendMessage {
            thread: home.start.id,
            id: MessageId::made_at(7),
            content: vec![Block::text(text)],
            seen: None,
            reply_to: None,
        };
        send_message(home.gateway.clone(), home.someone(), asked)
    };
    let edits = || {
        let asked = EditMessage {
            thread: home.start.id,
            message: MessageId::made_at(7),
            content: vec![Block::text("/goal All tests pass")],
            edit: None,
        };
        edit_message(home.gateway.clone(), home.someone(), asked)
    };
    for refused in [
        at_once(says("/goal All tests pass")),
        at_once(says("/goal clear")),
        at_once(edits()),
    ] {
        let Err(GatewayError::Worker(why)) = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(why.kind, RpcErrorKind::Other, "an app never tries it again");
    }
    assert!(
        home.near
            .wasnt_asked(|what| matches!(what, GatewayRequest::Thread(_)))
    );
}

#[tokio::test]
async fn a_device_on_0_4_0_never_takes_a_newer_word_for_a_goal() {
    let home = Home::new();
    let device = home.near.id;
    let mut index = home.gateway.with(|core| core.view().index().clone());
    let threads = &mut index.workers.get_mut(&device).unwrap().threads;
    threads.pauses_goals = false;
    let refused = |text: &str| {
        let content = [Block::text(text)];
        let can = can_run_goal_command(&index, device, &content, true);
        can.err().map(|why| why.to_string())
    };
    for text in ["/goal clear", "/goal resume", "/goal stop the leak"] {
        assert_eq!(refused(text), None, "{text}");
    }
    for text in ["/goal pause", "/goal stop", "/goal Clear"] {
        let why = refused(text).unwrap();
        assert!(why.contains("needs an update"), "{text}: {why}");
    }
}

#[tokio::test]
async fn a_paused_goal_resumed_and_edited_while_its_device_is_off_goes_on() {
    let mut home = Home::new();
    let thread = home.start.id;
    let goal = MessageId::made_at(5);
    let mut paused = home.its();
    for kind in [
        EventKind::GoalSet {
            id: goal,
            text: "Tests pass".into(),
        },
        EventKind::GoalStuck {
            id: goal,
            why: StuckBy::Paused,
            note: "Paused".into(),
        },
    ] {
        let (seq, at_ms) = (paused.seq + 1, 1);
        paused.apply(&Event { seq, at_ms, kind }).unwrap();
    }
    let its = [(thread, paused)];
    home.has(&home.near, &its);
    home.works();
    home.is_off();
    let asked = ResumeGoal { thread, goal };
    at_once(resume_goal(home.gateway.clone(), home.someone(), asked)).unwrap();
    let text = "All tests pass".to_owned();
    let asked = EditGoal { thread, goal, text };
    at_once(edit_goal(home.gateway.clone(), home.someone(), asked)).unwrap();
    let shown = home.listed().summary.goal.unwrap();
    assert_eq!((&*shown.text, shown.stuck), ("All tests pass", None));
    home.comes_back_with(&its);
    let text = "All tests pass".to_owned();
    let edits = is_told(ThreadCommand::EditGoal { goal, text });
    let order = home.near.is_asked(edits).await;
    let resumes = is_told(ThreadCommand::ResumeGoal { goal });
    assert!(
        home.near.wasnt_asked(&resumes),
        "it goes on with the new text"
    );
    home.near.answers(&home.gateway, order, &Value::Null);
    home.near.is_asked(resumes).await;
}

#[tokio::test]
async fn a_device_that_went_back_to_keeping_no_goals_still_gets_messages() {
    let mut home = Home::new();
    let (thread, goal) = (home.start.id, MessageId::made_at(5));
    home.is_older = true;
    home.says_hello(&home.near, true);
    let mut its = home.its();
    let (seq, text) = (its.seq + 1, "Tests pass".to_owned());
    let kind = EventKind::GoalSet { id: goal, text };
    its.apply(&Event {
        seq,
        at_ms: 1,
        kind,
    })
    .unwrap();
    home.has(&home.near, &[(thread, its.clone())]);
    home.works();
    home.is_off();
    let asked = ClearGoal { thread, goal };
    at_once(clear_goal(home.gateway.clone(), home.someone(), asked)).unwrap();
    soon(home.writes(None)).await.unwrap();
    its.goal = None;
    let its = [(thread, its)];
    home.comes_back_with(&its);
    let is_said = |what: &GatewayRequest| matches!(what, GatewayRequest::Thread(its) if matches!(its.command, ThreadRequest::ThreadCommand(ThreadCommand::Send { .. })));
    home.near.is_asked(is_said).await;
}

#[tokio::test]
async fn a_later_pause_is_left_alone() {
    let mut home = Home::new();
    let paused = home.waits_and_is_paused();
    home.has(&home.near, &[(home.start.id, paused.clone())]);
    home.works();
    home.is_off();
    at_once(home.says_not_to_resume()).unwrap();
    let mut later = paused;
    let kind = EventKind::Paused {
        window: "5h".into(),
        until_ms: 9,
        auto_resume: true,
        tries_again: false,
        cut_off: None,
    };
    let (seq, at_ms) = (later.seq + 1, 2);
    later.apply(&Event { seq, at_ms, kind }).unwrap();
    home.comes_back_with(&[(home.start.id, later)]);
    meh_testing::until(async || home.still_owed(), |owed| *owed == 0).await;
    let about_a_pause = |what: &GatewayRequest| matches!(what, GatewayRequest::Thread(its) if matches!(its.command, ThreadRequest::ThreadCommand(ThreadCommand::DontResume { .. })));
    assert!(home.near.wasnt_asked(about_a_pause));
    assert!(home.listed().summary.pause().unwrap().goes_on);
    let (thread, until_ms) = (home.start.id, Some(7));
    let asked = DontResume { thread, until_ms };
    at_once(dont_resume(home.gateway.clone(), home.someone(), asked)).unwrap();
    assert!(
        home.near.wasnt_asked(about_a_pause),
        "it's about the one before"
    );
}

#[tokio::test]
async fn notes_go_with_the_extensions_that_were_removed_together() {
    const GONE: [&str; 2] = ["own:acme", "own:toy"];
    let mut home = Home::new();
    home.lists();
    home.works();
    home.is_off();
    for by in GONE {
        at_once(home.notes(by, json!(1))).unwrap();
    }
    let removes = |state: &mut meh_link::shared::State| {
        let gone = Stamp {
            ms: u64::MAX,
            count: 0,
            device: home.near.id,
        };
        let all = GONE.map(|by| (by.to_owned(), gone));
        state.extensions_gone.extend(all);
        Ok(())
    };
    home.gateway
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(removes)
            })
        })
        .unwrap();
    assert!(home.listed().summary.notes.is_empty());
    home.comes_back_with(&[(home.start.id, home.its())]);
    assert!(home.listed().summary.notes.is_empty());
    let is_note = |by: &str, note: Value| {
        let by = by.to_owned();
        is_told(ThreadCommand::Note { by, note })
    };
    for by in GONE {
        let forgets = home.near.is_asked(is_note(by, Value::Null)).await;
        home.near.answers(&home.gateway, forgets, &Value::Null);
    }
    meh_testing::until(async || home.still_owed(), |owed| *owed == 0).await;
    for by in GONE {
        assert!(home.near.wasnt_asked(is_note(by, json!(1))));
    }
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
    let is_choosing = |what: &GatewayRequest| {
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
        let is_pinning = |what: &GatewayRequest| {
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

#[tokio::test]
async fn a_device_is_checked_again_once_the_agent_that_sets_it_up_stops() {
    let mut home = Home::new();
    let sets_up = SetupNote {
        extension: "own:phone".to_owned(),
        installation: None,
        devices: [home.near.id, home.far.id].into(),
    };
    let is_checked = |what: &GatewayRequest| {
        matches!(
            what,
            GatewayRequest::Worker(worker)
                if matches!(&worker.command, WorkerCommand::CheckExtension(its)
                    if its.extension == "own:phone")
        )
    };
    let (main, below) = (home.start.id, ThreadId::made_at(2));
    let says = |home: &Home, thread, runs: bool| {
        let mut summary = home.its();
        let on = match thread == main {
            true => {
                summary.notes = sets_up.notes();
                &home.near
            }
            false => {
                summary.parent = Some(main);
                &home.far
            }
        };
        summary.patch("running", runs);
        home.says(on, thread, summary);
    };
    says(&home, main, true);
    says(&home, below, true);
    assert!(home.near.wasnt_asked(is_checked) && home.far.wasnt_asked(is_checked));
    says(&home, below, false);
    home.far.is_asked(is_checked).await;
    assert!(home.near.wasnt_asked(is_checked), "it isn't about this one");
    says(&home, main, false);
    home.near.is_asked(is_checked).await;
    home.far.is_asked(is_checked).await;
    says(&home, main, false);
    assert!(home.near.wasnt_asked(is_checked));
}

#[tokio::test]
async fn a_goal_command_that_cant_work_is_refused_before_anything_starts() {
    let mut home = Home::new();
    let mut its = home.its();
    its.archived = Some(Archived::ByHand);
    home.has(&home.near, &[(home.start.id, its)]);
    home.works();
    let asked = SendMessage {
        thread: home.start.id,
        id: MessageId::made_at(7),
        content: vec![Block::text("/goal clear")],
        seen: None,
        reply_to: None,
    };
    let sent = send_message(home.gateway.clone(), home.someone(), asked);
    let start = StartThread {
        id: ThreadId::made_at(9),
        content: vec![Block::text("/goal clear")],
        may_wait: true,
        ..home.start.clone()
    };
    let started = start_thread(home.gateway.clone(), home.someone(), start);
    for refused in [at_once(sent).err(), at_once(started).err()] {
        let why = refused.expect("a refusal").to_string();
        assert!(why.contains("there's no goal to clear"), "{why}");
    }
    let index = home.gateway.index();
    assert!(index.starting.is_empty() && index.held_messages.is_empty());
    let is_told = |what: &GatewayRequest| matches!(what, GatewayRequest::Thread(_));
    assert!(home.near.wasnt_asked(is_told));
}

#[tokio::test]
async fn a_device_that_does_not_know_replies_refuses_reply_to_messages() {
    let mut home = Home::new();
    home.is_older = true;
    home.says_hello(&home.near, true);
    home.has(&home.near, &[(home.start.id, home.its())]);
    home.works();
    let reply = meh_proto::event::ReplyTo::message(
        MessageId::made_at(2),
        3,
        "Earlier message".into(),
        false,
    );
    let asked = SendMessage {
        thread: home.start.id,
        id: MessageId::made_at(7),
        content: vec![Block::text("Follow up")],
        seen: None,
        reply_to: Some(reply),
    };
    let refused = at_once(send_message(home.gateway.clone(), home.someone(), asked));
    let Err(GatewayError::Worker(why)) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(why.kind, RpcErrorKind::TooOld);
    let is_told = |what: &GatewayRequest| matches!(what, GatewayRequest::Thread(_));
    assert!(home.near.wasnt_asked(is_told));
}

#[tokio::test]
async fn a_queued_reply_is_refused_when_an_older_worker_comes_back() {
    let mut home = Home::new();
    home.has(&home.near, &[(home.start.id, home.its())]);
    home.works();
    home.is_off();
    let reply = meh_proto::event::ReplyTo::message(
        MessageId::made_at(2),
        3,
        "Earlier message".into(),
        false,
    );
    let asked = SendMessage {
        thread: home.start.id,
        id: MessageId::made_at(8),
        content: vec![Block::text("Queued follow up")],
        seen: None,
        reply_to: Some(reply),
    };
    send_message(home.gateway.clone(), home.someone(), asked)
        .await
        .unwrap();
    home.near.comes_back(&home.gateway);
    let mut info = home.gateway.index().workers[&home.near.id].clone();
    info.online = true;
    info.threads.knows_replies = false;
    let its = BTreeMap::from([(home.start.id, (home.project(), home.its()))]);
    home.near.reports(&home.gateway, hello(info, its));
    let why_not = || {
        home.gateway
            .index()
            .held_messages
            .get(&home.start.id)
            .and_then(|all| all.first())
            .and_then(|held| held.not_sent.clone())
    };
    meh_testing::until(async || why_not(), |why| why.is_some()).await;
    assert!(why_not().unwrap().contains("needs an update"));
    let is_told = |what: &GatewayRequest| matches!(what, GatewayRequest::Thread(_));
    assert!(home.near.wasnt_asked(is_told));
}

#[tokio::test]
async fn an_older_device_drops_ambient_open_file_reply_instead_of_refusing() {
    let mut home = Home::new();
    home.is_older = true;
    home.says_hello(&home.near, true);
    home.has(&home.near, &[(home.start.id, home.its())]);
    home.works();
    let ambient = meh_proto::event::ReplyTo::open_file("report.md".into(), "report.md".into());
    let asked = SendMessage {
        thread: home.start.id,
        id: MessageId::made_at(9),
        content: vec![Block::text("Looks good")],
        seen: None,
        reply_to: Some(ambient),
    };
    let sent = tokio::spawn(send_message(home.gateway.clone(), home.someone(), asked));
    let is_plain = |what: &GatewayRequest| {
        matches!(
            what,
            GatewayRequest::Thread(asked)
                if matches!(
                    &asked.command,
                    ThreadRequest::ThreadCommand(ThreadCommand::Send { reply_to: None, .. })
                )
        )
    };
    let order = home.near.is_asked(is_plain).await;
    home.near.answers(&home.gateway, order, &Value::Null);
    sent.await.unwrap().unwrap();
}

#[tokio::test]
async fn marking_a_subthread_unread_is_a_no_op() {
    let mut home = Home::new();
    let parent = ThreadId::made_at(99);
    let mut sub = home.its();
    sub.parent = Some(parent);
    home.has(&home.near, &[(home.start.id, sub)]);
    home.marks_unread().await.unwrap();
    assert_eq!(home.unread(), None);
    assert!(home.near.wasnt_asked(is_told(ThreadCommand::Unread)));
    assert!(
        !home
            .gateway
            .index()
            .notifications
            .unread
            .contains_key(&home.start.id)
    );
    assert!(ThreadCommand::Unread.is_too_late(&home.listed().summary));
}

#[tokio::test]
async fn suggest_title_relays_to_worker_and_rejects_expired_threads() {
    let mut home = Home::new();
    home.says_hello(&home.near, true);
    home.has(&home.near, &[(home.start.id, home.its())]);
    home.works();

    let asked = SuggestTitle {
        thread: home.start.id,
        current: Some("Old name".into()),
    };
    let suggested = tokio::spawn(suggest_title(home.gateway.clone(), home.someone(), asked));
    let is_suggest = |what: &GatewayRequest| {
        matches!(
            what,
            GatewayRequest::Thread(its)
                if matches!(
                    &its.command,
                    ThreadRequest::SuggestTitle(req) if req.current.as_deref() == Some("Old name")
                )
        )
    };
    let order = home.near.is_asked(is_suggest).await;
    home.near.answers(
        &home.gateway,
        order,
        &serde_json::to_value(SuggestedTitle {
            title: "Fix token refresh".into(),
        })
        .unwrap(),
    );
    assert_eq!(
        suggested.await.unwrap().unwrap(),
        SuggestedTitle {
            title: "Fix token refresh".into()
        }
    );

    let mut expired = home.its();
    expired.expired_at_ms = Some(1);
    home.has(&home.near, &[(home.start.id, expired)]);
    let refused = suggest_title(
        home.gateway.clone(),
        home.someone(),
        SuggestTitle {
            thread: home.start.id,
            current: None,
        },
    )
    .await;
    assert!(refused.is_err());
}
