use super::{
    super::{clicking::click_in_settings, looking::turns},
    *,
};
use crate::gateway::{
    bench::allow_writes,
    components::{exports::begins_sending, views},
    shared::account,
};
use meh_link::api::{
    exports::SendThreadsTo,
    views::{ClickInSettings, Did, Inside, SettingsIn},
};
use meh_proto::id::ClickId;

const NEW: &str = "https://acme.dev/new";
const KEYS: &str = "https://acme.dev/keys";
const CODE: &str = "import { extension, ui } from \"meh\";
    const post = (its) => its.post(\"https://acme.dev/new\", { a: 1 });
    const picks = (its, label) =>
        its.send_threads_to({ url: \"https://acme.dev/keys\", pointer: \"/dsn\", label });
    export default extension({
        settings: () => ui.text(\"Settings\"),
        settings_actions: {
            makes: post,
            async then_breaks(its) { await post(its); throw new Error(\"No luck\"); },
            looks() {},
            async hides_it(its) { await post(its).catch(() => {}); },
            picks,
            ends: (its) => its.send_threads_to(null),
        },
    });";

struct Office {
    acme: Acme,
    bench: Bench,
}

impl Office {
    async fn opens() -> Self {
        let (acme, bench) = Acme::opens().await;
        acme.keeps(acting(CODE, |its| {
            its["api"] = json!(3);
            its["settings_writes"] = json!(true);
        }));
        acme.signs_in().await;
        acme.says(NEW, 200, None, json!({}));
        let keys = json!({"dsn": "https://shop@o1.ingest.acme.dev/42"});
        acme.says(KEYS, 200, None, keys);
        Self { acme, bench }
    }

    fn click(&self, does: &str, about: &str) -> ClickInSettings {
        let state = self.acme.gateway.index().state;
        let id = self.acme.id.as_str();
        ClickInSettings {
            extension: self.acme.id,
            inside: SettingsIn::Its,
            click: ClickId::made_at(1),
            from: state.who_answers(id, Inside::Settings).unwrap(),
            action: json!({"does": does, "about": about}),
            at: None,
        }
    }

    fn sends(&self, asked: &ClickInSettings) -> JoinHandle<Result<Did>> {
        let clicked = (self.acme.gateway.clone(), self.acme.caller(), asked.clone());
        tokio::spawn(async move {
            let clicked = click_in_settings(clicked.0, clicked.1, clicked.2).await;
            clicked.map(|its| its.did)
        })
    }

    async fn clicks(&self, asked: &ClickInSettings) -> Result<Did> {
        meh_testing::soon(self.sends(asked)).await.unwrap()
    }

    async fn does(&self, what: &str, about: &str) -> Did {
        self.clicks(&self.click(what, about)).await.unwrap()
    }

    fn goes_to(&self) -> Option<String> {
        let state = self.acme.gateway.index().state;
        state
            .destinations
            .get(&self.acme.id)
            .map(|its| its.label.clone())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_says_what_the_service_did_and_so_does_the_log() {
    let office = Office::opens().await;
    let acme = &office.acme;
    let makes = office.click("makes", "");
    for _ in 0..2 {
        assert_eq!(office.clicks(&makes).await.unwrap(), Did::DONE);
    }
    assert_eq!(acme.wrote().len(), 1);
    let last = || office.bench.audited().pop().unwrap();
    assert_eq!(
        last(),
        "clicked makes in the settings of own:acme, which worked"
    );
    let but = office.does("then_breaks", "").await;
    let is_it = |did: &Did| matches!(did, Did::Done { but: Some(why), .. } if why == "No luck");
    assert!(is_it(&but), "{but:?}");
    acme.says(NEW, 400, None, json!({}));
    let refused = office.does("makes", "").await;
    assert!(matches!(refused, Did::Refused { .. }), "{refused:?}");
    assert_eq!(office.does("hides_it", "").await, Did::DID_NOTHING);
    assert!(last().ends_with("hides_it in the settings of own:acme, which did nothing"));
    assert_eq!(office.does("looks", "").await, Did::DID_NOTHING);
    acme.says(NEW, 502, None, json!({}));
    let lost = office.click("makes", "");
    for asked in [&lost, &lost, &office.click("hides_it", "")] {
        let did = office.clicks(asked).await.unwrap();
        assert!(matches!(did, Did::MayHaveWorked { .. }), "{did:?}");
    }
    assert!(last().ends_with("hides_it in the settings of own:acme, which may have worked"));
    assert_eq!(acme.wrote().len(), 5, "each asked once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_choice_and_its_answer_are_kept_together_or_not_at_all() {
    let office = Office::opens().await;
    assert_eq!(office.does("picks", "Shop").await, Did::DONE);
    let mut refused = 0;
    let ended = loop {
        let ends = office.click("ends", "");
        let database = office.bench.refuse_write(refused + 1);
        let did = office.clicks(&ends).await;
        allow_writes(&database);
        let kept = |gateway: &Gateway| {
            let its = gateway.with(|core| views::receipt(&core.view(), ends.click));
            its.and_then(|its| its.did)
        };
        if did.as_ref().is_ok_and(|did| *did == Did::DONE) {
            break kept(&office.bench.opened_again());
        }
        refused += 1;
        assert_eq!(office.goes_to().as_deref(), Some("Shop"), "write {refused}");
        assert_ne!(kept(&office.acme.gateway), Some(Did::DONE));
    };
    assert!(refused > 1, "{refused}");
    assert_eq!((office.goes_to(), ended), (None, Some(Did::DONE)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_that_waited_doesnt_undo_a_newer_choice() {
    let office = Office::opens().await;
    let gateway = &office.acme.gateway;
    for inside in [SettingsIn::Its, SettingsIn::General] {
        assert_eq!(office.does("picks", "Shop").await, Did::DONE);
        let mut held = vec![];
        while held.len() < 4 {
            held.push(turns(gateway).for_a_click().await);
        }
        let ends = ClickInSettings {
            inside,
            ..office.click("ends", "")
        };
        let click = Some(ends.click);
        let ends = office.sends(&ends);
        let has_begun = async || {
            let may = gateway.with(|core| account::may_choose(&core.view(), click));
            may.is_ok()
        };
        meh_testing::until(has_begun, |has| *has).await;
        let newer = SendThreadsTo {
            extension: office.acme.id,
            drawn_for: office.acme.drawn_for(),
            url: KEYS.to_owned(),
            pointer: "/dsn".to_owned(),
            label: "Desk".to_owned(),
            value: Value::Null,
            click: None,
        };
        let newer = begins_sending(gateway.clone(), office.acme.caller(), newer, |_| Ok(()));
        meh_testing::soon(newer).await.unwrap();
        drop(held);
        let did = meh_testing::soon(ends).await.unwrap().unwrap();
        assert_eq!(did, Did::Changed);
        assert_eq!(office.goes_to().as_deref(), Some("Desk"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_goes_on_for_who_signed_in_before() {
    let office = Office::opens().await;
    let acme = &office.acme;
    let picks = office.click("picks", "Shop");
    acme.holds_its_answers();
    acme.asked();
    let picking = office.sends(&picks);
    acme.is_asked_for(KEYS).await;
    acme.signs_in().await;
    acme.answers_again();
    let did = meh_testing::soon(picking).await.unwrap().unwrap();
    assert_eq!((did, office.goes_to()), (Did::Changed, None));
    assert_eq!(office.clicks(&picks).await.unwrap(), Did::Changed);
    let old = ClickInSettings {
        click: ClickId::made_at(1),
        ..picks
    };
    assert_eq!(office.clicks(&old).await.unwrap(), Did::Changed);
}
