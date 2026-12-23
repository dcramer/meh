use super::{
    super::clicking::{click_in_panel, click_in_settings},
    *,
};
use crate::gateway::together::threads::does_whats_clicked;
use meh_extensions::Say;
use meh_link::api::views::{ClickInPanel, ClickInSettings, Clicked, Did, Inside, SettingsIn};
use meh_proto::id::ClickId;

const DOES: &str =
    "panel(thread) { return ui.text(`kept ${JSON.stringify(thread.kept ?? null)}`); },
    actions: {
        async all(thread) {
            await thread.keep({ n: 1 });
            await thread.send(\"Fix it\");
        },
        async starts(thread) { await thread.start({ title: \"New\", text: \"Go\", keep: 7 }); },
        async chooses(thread) { await thread.keep({ n: 2 }); await thread.choose({ all: true }); },
        async reads(thread) { await thread.read(\"a\"); await thread.send(\"Read it\"); },
        async breaks(thread) { await thread.keep({ n: 3 }); throw new Error(\"No luck\"); },
        async empty(thread) { await thread.keep({ n: 4 }); await thread.send(\" \"); },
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
            from: state.who_answers(TOY, Inside::Thread).unwrap(),
            action: json!({"does": does}),
            at: None,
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
    assert!(why.contains("in the desktop app"), "{why}");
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
        gateway.keeps(TOY, toy(&its, "panel() { return ui.text(\"New\"); }"));
    };
    desk.there.lock().unwrap().while_it_looks = Some(Box::new(updates));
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
    let caller = desk.clicker(desk.laptop.id);
    let does = || {
        let said = vec![
            Say::Keep { keep: json!(1) },
            Say::Send { text: "Go".into() },
            Say::Choose { choice: json!(2) },
        ];
        let its = (desk.thread, TOY);
        let mut core = desk.gateway.core();
        does_whats_clicked(&mut core, &caller, its, said, |_, _| Ok(())).map(drop)
    };
    assert!(desk.bench.refused_at_each_write(does) > 2);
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
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_in_settings_says_what_the_service_did() {
    let (acme, _bench) = Acme::opens().await;
    let code = "import { extension, ui } from \"meh\";
        const post = (its) => its.post(\"https://acme.dev/new\", { a: 1 });
        export default extension({
            settings: () => ui.text(\"Settings\"),
            settings_actions: {
                makes: post,
                async then_breaks(its) { await post(its); throw new Error(\"No luck\"); },
                async hides_it(its) { await post(its).catch(() => {}); },
            },
        });";
    let mut its = package(|its| {
        its["api"] = json!(3);
        its["settings_writes"] = json!(true);
    });
    its.code = code.into();
    let mut manifest: Value = serde_json::from_str(&its.manifest).unwrap();
    manifest["description"] = json!("");
    its.manifest = manifest.to_string().into();
    acme.keeps(its);
    acme.signs_in().await;
    let ids = [0, 1, 2, 3, 4, 5].map(ClickId::made_at);
    let clicks = async |does: &str, at: usize| {
        let state = acme.gateway.index().state;
        let asked = ClickInSettings {
            extension: acme.id,
            inside: SettingsIn::Its,
            click: ids[at],
            from: state
                .who_answers(acme.id.as_str(), Inside::Settings)
                .unwrap(),
            action: json!({"does": does}),
            at: None,
        };
        let clicked = click_in_settings(acme.gateway.clone(), acme.caller(), asked);
        meh_testing::soon(clicked).await.unwrap().did
    };
    let new = "https://acme.dev/new";
    acme.says(new, 200, None, json!({}));
    assert_eq!(clicks("makes", 1).await, Did::DONE);
    assert_eq!(clicks("makes", 1).await, Did::DONE);
    assert_eq!(acme.wrote().len(), 1);
    let but = clicks("then_breaks", 2).await;
    let is_it = |did: &Did| matches!(did, Did::Done { but: Some(why), .. } if why == "No luck");
    assert!(is_it(&but), "{but:?}");
    acme.says(new, 400, None, json!({}));
    assert!(matches!(clicks("makes", 3).await, Did::Refused { .. }));
    acme.says(new, 502, None, json!({}));
    for at in [4, 4, 5] {
        let does = if at == 5 { "hides_it" } else { "makes" };
        let did = clicks(does, at).await;
        assert!(matches!(did, Did::MayHaveWorked { .. }), "{did:?}");
    }
    assert_eq!(acme.wrote().len(), 4, "each asked once");
}
