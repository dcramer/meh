use super::{super::actions::click_in_panel, *};
use crate::{
    Step,
    components::views::{self, Receipt},
    now_ms,
    workflows::{permissions::decline_permission, threads::does_whats_clicked},
};
use meh_extensions::Say;
use meh_link::api::{
    permissions::{DeclinePermission, PermissionState},
    views::{ClickInPanel, Clicked, Did, Inside},
};
use meh_proto::{event::Archived, id::ClickId};

const DOES: &str = "render(thread) {
        if (thread.saved === \"no view\") throw new Error(\"No view\");
        return ui.text(`kept ${JSON.stringify(thread.saved ?? null)}`);
    },
    actions: {
        async all(thread) {
            await thread.save({ n: 1 });
            await thread.send(\"Fix it\");
        },
        async starts(thread) { await thread.start({ title: \"New\", text: \"Go\", save: 7 }); },
        async chooses(thread) { await thread.save({ n: 2 }); await thread.save_for_project({ all: true }); },
        async reads(thread) { await thread.read(\"a\"); await thread.send(\"Read it\"); },
        looks() {},
        async breaks(thread) { await thread.save({ n: 3 }); throw new Error(\"No luck\"); },
        async clears(thread) { await thread.save({ n: 5 }); await thread.save(undefined); },
        async if_yes(thread) {
            if ((await thread.read(\"a\")).text !== \"yes\") throw new Error(\"Not yet\");
            await thread.save({ n: 6 });
        },
        async too_much(thread) { await thread.save(\"no view\"); },
        async empty(thread) { await thread.save({ n: 4 }); await thread.send(\" \"); },
    }";

fn desk() -> Desk {
    Desk::with(toy(&json!({"scopes": {"say": true, "read": true}}), DOES))
}

impl Desk {
    fn clicker(&self, on_the: DeviceId) -> Caller {
        self.gateway.lets_in(on_the, &[Scope::Operate]).unwrap()
    }

    fn click(&self, does: &str, at: u64) -> ClickInPanel {
        let state = self.gateway.index().state;
        ClickInPanel {
            thread: self.thread,
            panel: TOY.to_owned(),
            click: ClickId::made_at(at),
            from: state.who_answers(TOY, Inside::Thread, None).unwrap(),
            action: json!({"does": does}),
            at: None,
            page_hash: None,
            user_activation: true,
            supports_prompt: false,
            supports_copy: false,
        }
    }

    async fn clicks(&self, on_the: DeviceId, asked: &ClickInPanel) -> Result<Clicked> {
        clicks(&self.gateway, self.clicker(on_the), asked).await
    }

    fn sent(&self) -> Vec<String> {
        let index = self.gateway.index();
        let held = index.held_messages.get(&self.thread);
        let held = held.into_iter().flatten();
        held.map(|its| json!(its.content).to_string()).collect()
    }

    fn is_archived(&self) {
        self.goes_on([EventKind::archived(Archived::ByHand)]);
    }

    fn note(&self) -> Option<Value> {
        let index = self.gateway.index();
        index.threads[&self.thread].summary.notes.get(TOY).cloned()
    }
}

async fn clicks(gateway: &Gateway, caller: Caller, asked: &ClickInPanel) -> Result<Clicked> {
    meh_testing::soon(click_in_panel(gateway.clone(), caller, asked.clone())).await
}

fn refused(clicked: Result<Clicked>) -> String {
    match clicked.unwrap().did {
        Did::Refused { why } => why,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_needs_a_click_to_send_or_start_and_not_to_save() {
    let scopes = json!({"say": true, "read": true, "html": true});
    let desk = Desk::with(toy(&json!({"api": 17, "scopes": scopes}), DOES));
    let runs = |does, at| ClickInPanel {
        user_activation: false,
        ..desk.click(does, at)
    };
    for (at, does) in [(1, "all"), (2, "starts")] {
        let clicked = desk.clicks(desk.phone, &runs(does, at)).await;
        assert_eq!(refused(clicked), "It needs a click or a key");
    }
    assert_eq!((desk.sent(), desk.note()), (vec![], None));
    let clicked = desk.clicks(desk.laptop.id, &runs("chooses", 3)).await;
    assert_eq!(clicked.unwrap().did, Did::DONE);
    assert_eq!(desk.note(), Some(json!({"n": 2})));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_that_never_stops_running_actions_is_stopped() {
    let desk = Desk::with(toy(&json!({"api": 17, "scopes": {"html": true}}), DOES));
    for at in 1..=30 {
        let clicked = desk.clicks(desk.phone, &desk.click("looks", at)).await;
        assert_eq!(clicked.unwrap().did, Did::DID_NOTHING);
    }
    let clicked = desk.clicks(desk.phone, &desk.click("looks", 31)).await;
    assert!(refused(clicked).contains("too many actions"));
}

#[tokio::test(flavor = "multi_thread")]
async fn no_click_answers_a_request_or_lifts_a_no() {
    let desk = desk();
    let agent = AgentGateway::new(desk.gateway.clone(), desk.worker.0);
    let asks = async |call: &str| {
        let asked = worker_rpc::Permission {
            thread: desk.thread,
            call: call.to_owned(),
            change: "rename_device".to_owned(),
            with: json!({"device": "gpu-2", "name": "Den"}),
        };
        for_agents::answers(&agent, asked.into()).await
    };
    let clicks_each = async |from: u64| {
        for (at, does) in (from..).zip(["all", "starts", "chooses"]) {
            let clicked = desk.clicks(desk.laptop.id, &desk.click(does, at)).await;
            assert!(matches!(clicked.unwrap().did, Did::Done { .. }), "{does}");
        }
    };
    asks("1").await.unwrap();
    let id = *desk.gateway.index().permissions.keys().next().unwrap();
    clicks_each(1).await;
    let state = desk.gateway.index().permissions[&id].state;
    assert_eq!(state, PermissionState::Waiting);

    let declined = DeclinePermission { permission: id };
    let who = desk.clicker(desk.phone);
    decline_permission(desk.gateway.clone(), who, declined)
        .await
        .unwrap();
    clicks_each(4).await;
    let why = asks("2").await.unwrap_err().to_string();
    assert!(why.contains("they said no"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_counts_once_however_often_it_is_sent() {
    let desk = desk();
    let click = desk.click("all", 1);
    let (one, other) = tokio::join!(
        desk.clicks(desk.phone, &click),
        desk.clicks(desk.phone, &click)
    );
    let (one, other) = (one.unwrap(), other.unwrap());
    assert_eq!((&one.did, &other.did), (&Did::DONE, &Did::DONE));
    let now = says(one.now.unwrap());
    assert_eq!(now, r#"kept {"n":1}"#);
    assert_eq!(desk.sent().len(), 1);
    assert_eq!(desk.note(), Some(json!({"n": 1})));

    let again = desk.bench.opened_again();
    let caller = again.lets_in(desk.phone, &[Scope::Operate]).unwrap();
    let after_a_restart = clicks(&again, caller, &click).await.unwrap();
    assert_eq!(after_a_restart.did, Did::DONE);
    assert_eq!(again.index().held_messages[&desk.thread].len(), 1);

    let elses = desk.clicks(desk.laptop.id, &click).await;
    assert!(elses.unwrap_err().to_string().contains("another click"));
    let another = ClickInPanel {
        action: json!({"does": "starts"}),
        ..click
    };
    assert!(desk.clicks(desk.phone, &another).await.is_err());
    let second = desk.clicks(desk.phone, &desk.click("all", 2)).await;
    assert_eq!(second.unwrap().did, Did::DONE);
    assert_eq!(desk.sent().len(), 2, "two clicks are two");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_that_starts_a_thread_says_which() {
    let desk = desk();
    let click = desk.click("starts", 1);
    let clicked = desk.clicks(desk.laptop.id, &click).await.unwrap();
    let Did::Done {
        thread: Some(new), ..
    } = clicked.did
    else {
        panic!("{clicked:?}")
    };
    let again = desk.clicks(desk.laptop.id, &click).await.unwrap();
    assert_eq!(again.did, clicked.did);
    let index = desk.gateway.index();
    let start = &index.starting[&new].start;
    assert_eq!(start.title.as_deref(), Some("New"));
    assert_eq!(start.notes, [(TOY.to_owned(), json!(7))].into());
    assert_eq!(index.starting.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn all_of_a_click_happens_or_nothing() {
    let desk = desk();
    let phone = desk.phone;
    let why = refused(desk.clicks(phone, &desk.click("chooses", 1)).await);
    assert!(why.contains("turned off for this device"), "{why}");
    let looked = desk.clicks(phone, &desk.click("looks", 5)).await;
    assert_eq!(looked.unwrap().did, Did::DID_NOTHING);
    let why = refused(desk.clicks(phone, &desk.click("breaks", 2)).await);
    assert!(why.contains("No luck"), "{why}");
    let why = refused(desk.clicks(phone, &desk.click("empty", 3)).await);
    assert!(why.contains("nothing in that message"), "{why}");
    let why = refused(desk.clicks(phone, &desk.click("nope", 4)).await);
    assert!(why.contains("no action called nope"), "{why}");
    let old = ClickInPanel {
        from: "older".to_owned(),
        ..desk.click("all", 5)
    };
    assert_eq!(desk.clicks(phone, &old).await.unwrap().did, Did::Changed);
    assert_eq!((desk.note(), desk.sent().len()), (None, 0));
    let laptop = desk.laptop.id;
    let chosen = desk.clicks(laptop, &desk.click("chooses", 6)).await;
    assert_eq!(chosen.unwrap().did, Did::DONE);
    let state = desk.gateway.index().state;
    let choices = &state.projects.values().next().unwrap().choices;
    assert_eq!(choices.get(TOY), Some(&json!({"all": true})));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_in_one_that_is_updated_meanwhile_does_nothing() {
    let desk = desk();
    desk.has("a", "one");
    let gateway = desk.gateway.clone();
    let updates = move || {
        let its = json!({"scopes": {"say": true}});
        gateway.keeps(TOY, toy(&its, "render() { return ui.text(\"New\"); }"));
    };
    desk.there.lock().unwrap().while_it_looks_at = Some((|_| true, Box::new(updates)));
    let clicked = desk.clicks(desk.phone, &desk.click("reads", 1)).await;
    let clicked = clicked.unwrap();
    assert_eq!(clicked.did, Did::Changed);
    assert_eq!(says(clicked.now.unwrap()), "New");
    assert_eq!(desk.sent().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_for_a_device_that_is_away_waits() {
    let desk = desk();
    let (all, reads) = (desk.click("all", 1), desk.click("reads", 2));
    desk.gateway.unlink(desk.worker.0, desk.worker.1);
    let clicked = desk.clicks(desk.phone, &all).await.unwrap();
    assert_eq!(clicked.did, Did::DONE);
    assert_eq!(desk.sent().len(), 1);
    let error = desk.clicks(desk.phone, &reads).await.unwrap_err();
    assert!(error.is_off(), "{error}");
    assert_eq!(desk.sent().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disk_that_fails_at_any_write_leaves_nothing_of_a_click() {
    let desk = desk();
    desk.is_archived();
    let caller = desk.clicker(desk.laptop.id);
    let click = ClickId::made_at(1);
    let does = || {
        let said = vec![
            Say::Keep { keep: json!(0) },
            Say::Keep { keep: json!(1) },
            Say::Send { text: "Go".into() },
            Say::Choose { choice: json!(2) },
        ];
        let its = (desk.thread, TOY);
        let mut core = desk.gateway.core();
        let receipt = Receipt {
            by: caller.device(),
            on: String::new(),
            at_ms: now_ms(),
            did: Some(Did::DONE),
        };
        let keeps = |step: &mut Step, _| views::keeps(step, click, receipt);
        does_whats_clicked(&mut core, &caller, its, said, keeps).map(drop)
    };
    assert!(desk.bench.refused_at_each_write(does) > 4);
    assert_eq!(desk.note(), Some(json!(1)));
    let summary = desk.gateway.index().threads[&desk.thread].summary.clone();
    assert_eq!(summary.archived, None, "it's back, with its note");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_in_an_archived_thread_brings_it_back_only_if_it_works() {
    let desk = desk();
    desk.is_archived();
    let archived = || {
        let index = desk.gateway.index();
        index.threads[&desk.thread].summary.archived
    };
    let why = refused(desk.clicks(desk.phone, &desk.click("empty", 1)).await);
    assert!(why.contains("nothing in that message"), "{why}");
    assert_eq!(archived(), Some(Archived::ByHand));
    let clicked = desk.clicks(desk.phone, &desk.click("all", 2)).await;
    assert_eq!(clicked.unwrap().did, Did::DONE);
    assert_eq!((archived(), desk.sent().len()), (None, 1));
    assert_eq!(desk.note(), Some(json!({"n": 1})));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_click_kept_last_is_what_counts() {
    let desk = desk();
    let click = desk.click("clears", 1);
    assert_eq!(
        desk.clicks(desk.phone, &click).await.unwrap().did,
        Did::DONE
    );
    assert_eq!(desk.note(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_that_was_refused_stays_refused_when_its_sent_again() {
    let desk = desk();
    desk.has("a", "no");
    let click = desk.click("if_yes", 1);
    let old = ClickInPanel {
        from: "older".to_owned(),
        ..desk.click("if_yes", 2)
    };
    for text in ["no", "yes"] {
        desk.has("a", text);
        let why = refused(desk.clicks(desk.phone, &click).await);
        assert!(why.contains("Not yet"), "{why}");
        let did = desk.clicks(desk.phone, &old).await.unwrap().did;
        assert_eq!(did, Did::Changed);
    }
    assert_eq!(desk.note(), None);
    let anew = desk.clicks(desk.phone, &desk.click("if_yes", 3)).await;
    assert_eq!(anew.unwrap().did, Did::DONE);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_counts_even_if_what_it_leads_to_cant_be_shown() {
    let desk = desk();
    let click = desk.click("too_much", 1);
    let clicked = desk.clicks(desk.phone, &click).await.unwrap();
    assert_eq!(clicked.did, Did::DONE);
    assert_eq!(desk.note(), Some(json!("no view")));
    assert_eq!(says(clicked.now.unwrap()), "failed: No view (main.ts:4)");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_in_one_that_was_removed_says_that_it_changed() {
    let desk = desk();
    let click = desk.click("all", 1);
    let extension = TOY.to_owned();
    desk.gateway
        .set(Change::RemoveExtension { extension })
        .unwrap();
    let clicked = desk.clicks(desk.phone, &click).await.unwrap();
    assert_eq!((clicked.did, clicked.now), (Did::Changed, None));
    assert_eq!(desk.sent().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_in_mehs_own_reaches_the_device_once_even_if_nobody_hears_back() {
    let desk = desk();
    let merge = |at| ClickInPanel {
        panel: PULL_REQUEST_PANEL.to_owned(),
        from: String::new(),
        action: json!({"merge": {}}),
        ..desk.click("", at)
    };
    assert!(desk.clicks(desk.phone, &merge(1)).await.is_err());
    let laptop = desk.laptop.id;
    let (heard, unheard) = (merge(2), merge(3));
    for _ in 0..2 {
        let clicked = desk.clicks(laptop, &heard).await.unwrap();
        assert_eq!(clicked.did, Did::DONE);
    }
    let acted = || {
        let there = desk.there.lock().unwrap();
        there.acted.iter().filter(|its| !its.is_null()).count()
    };
    assert_eq!(acted(), 1);
    desk.there.lock().unwrap().is_cut_off = true;
    for _ in 0..2 {
        let clicked = desk.clicks(laptop, &unheard).await.unwrap();
        assert!(
            matches!(clicked.did, Did::MayHaveWorked { .. }),
            "{clicked:?}"
        );
    }
    assert_eq!(acted(), 2);
    let away = merge(4);
    assert!(desk.clicks(laptop, &away).await.unwrap_err().is_off());
    let gateway = &desk.gateway;
    let kept = gateway.with(|core| views::receipt(&core.view(), away.click));
    assert_eq!(kept, None, "it never went, so it may be sent again");
}
