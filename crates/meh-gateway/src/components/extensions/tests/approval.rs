use super::*;
use crate::{
    components::extensions::requests::{get_extension, get_extensions},
    test_harness::joins,
};
use meh_link::{
    api::{
        extensions::{
            GetExtension, GetExtensions,
            view_model::{Another, Button, ExtensionPageView, ExtensionsView},
        },
        permissions::Line,
    },
    pairing::DeviceKind,
};

impl Office {
    async fn lists_for(&self, caller: Caller) -> ExtensionsView {
        let gateway = self.bench.gateway.clone();
        get_extensions(gateway, caller, GetExtensions {})
            .await
            .unwrap()
    }

    async fn page_for(&self, caller: Caller) -> ExtensionPageView {
        let extension = TOY.parse().unwrap();
        let gateway = self.bench.gateway.clone();
        get_extension(gateway, caller, GetExtension { extension })
            .await
            .unwrap()
    }

    async fn adds_with(&self) -> Button {
        let list = self.lists_for(self.caller()).await;
        list.row(TOY).unwrap().button.clone().unwrap()
    }

    async fn updates_with(&self) -> Button {
        self.page_for(self.caller()).await.buttons.remove(0)
    }

    async fn presses(&self, button: &Button) -> Result<Option<Another>> {
        let [asked] = button.does.adds() else {
            panic!("{button:?}")
        };
        let gateway = self.bench.gateway.clone();
        add_extension(gateway, self.caller(), asked.adds.clone()).await
    }

    fn joins_as(&self, at: u64, kind: DeviceKind) -> Caller {
        let gateway = &self.bench.gateway;
        let id = joins(gateway, at, &format!("{kind:?}"), kind);
        gateway.lets_in(id, &[Scope::Read]).unwrap()
    }
}

fn may(button: &Button) -> Vec<(&str, bool)> {
    let asks = button.asks.as_ref().unwrap();
    let may = asks.extensions[0].may.iter();
    may.map(|it: &Line| (&*it.words, it.is_new)).collect()
}

const SAYS: (&str, bool) = ("Send messages and start threads", false);
const READS: &str = "Read any file in a thread's worktree";

#[tokio::test]
async fn two_apps_that_agree_or_one_that_never_heard_back_add_it_once() {
    let its = Office::offering(toy(&json!({"say": true}), "1"));
    let button = its.adds_with().await;
    let question = button.asks.as_ref().unwrap();
    assert_eq!((&*question.title, &*question.text), ("Add Toy?", "A toy."));
    assert_eq!(may(&button), [SAYS]);
    let before = its.bench.audited().len();
    for _ in 0..2 {
        assert_eq!(its.presses(&button).await.unwrap(), None);
    }
    assert_eq!(its.bench.audited()[before..], ["added the extension toy"]);
    let row = its.lists_for(its.caller()).await;
    assert_eq!(row.row(TOY).unwrap().button, None);
}

#[tokio::test]
async fn one_that_changed_while_its_question_was_open_is_asked_about_again() {
    let its = Office::offering(toy(&json!({"say": true}), "1"));
    let button = its.adds_with().await;
    its.offers(toy(&json!({"say": true, "read": true}), "2"));
    let another = its.presses(&button).await.unwrap().unwrap();
    assert!(another.why.contains("changed since"));
    assert_eq!((its.kept(), its.packages()), (None, vec![]));
    assert_eq!(may(&another.now), [(READS, false), SAYS]);
    assert_eq!(its.presses(&another.now).await.unwrap(), None);
    assert!(its.is_on());
}

#[tokio::test]
async fn an_update_that_asked_for_nothing_cant_become_one_that_does() {
    let its = Office::offering(toy(&json!({"say": true}), "2"));
    its.has(from(OLD, toy(&json!({"say": true}), "1")));
    let button = its.updates_with().await;
    assert_eq!((&*button.label, &button.asks), ("Update", &None));
    let had = its.kept().unwrap().mark;
    its.offers(toy(&json!({"say": true, "read": true}), "3"));
    let another = its.presses(&button).await.unwrap().unwrap();
    assert_eq!(its.mark(), had);
    assert_eq!(may(&another.now), [(READS, true), SAYS]);
    assert_eq!(its.presses(&another.now).await.unwrap(), None);
    assert_ne!(its.mark(), had);
}

#[tokio::test]
async fn one_thats_removed_or_installed_again_isnt_what_somebody_agreed_to() {
    let its = Office::offering(toy(&json!({"say": true, "read": true}), "2"));
    let old = || from(OLD, toy(&json!({"say": true}), "1"));
    its.has(old());
    let button = its.updates_with().await;
    its.removes();
    let gone = its.presses(&button).await.unwrap_err();
    assert!(matches!(gone, GatewayError::CantSet(CantSet::Gone(_))));
    assert_eq!(its.kept(), None);
    its.has(old());
    let had = its.kept().unwrap().mark;
    let another = its.presses(&button).await.unwrap().unwrap();
    assert_eq!(its.mark(), had);
    assert_eq!(its.presses(&another.now).await.unwrap(), None);
    assert_ne!(its.mark(), had);
}

#[tokio::test]
async fn a_client_only_gets_the_buttons_it_may_press() {
    let its = Office::offering(toy(&json!({"say": true}), "2"));
    let phone = its.joins_as(21, DeviceKind::Phone);
    let script = its.joins_as(22, DeviceKind::Script);
    for (caller, may) in [(phone, false), (script, true)] {
        let list = its.lists_for(caller.clone()).await;
        let row = list.row(TOY).unwrap();
        assert_eq!((row.button.is_some(), &row.says), (may, &None));
        its.has(from(OLD, toy(&json!({"say": true}), "1")));
        let page = its.page_for(caller).await;
        let labels: Vec<_> = page.buttons.iter().map(|its| &*its.label).collect();
        let all: &[_] = if may { &["Update", "Remove"] } else { &[] };
        assert_eq!(labels, all);
        its.removes();
    }
}

#[tokio::test]
async fn an_add_from_before_it_was_removed_is_asked_about_again() {
    let its = Office::offering(toy(&json!({"say": true}), "1"));
    let old = its.adds_with().await;
    assert_eq!(its.presses(&old).await.unwrap(), None);
    its.removes();
    let another = its.presses(&old).await.unwrap().unwrap();
    assert_eq!(its.kept(), None);
    assert_eq!(may(&another.now), [SAYS]);
    assert_eq!(its.presses(&another.now).await.unwrap(), None);
    assert!(its.is_on());
}

#[tokio::test]
async fn one_that_became_something_this_meh_cant_describe_isnt_asked_about() {
    let its = Office::offering(toy(&json!({"say": true}), "2"));
    let offered = [toy(&json!({"microphone": true}), "3"), {
        let mut newer = toy(&json!({}), "3");
        newer.manifest = newer.manifest.replace("\"api\":11", "\"api\":99").into();
        newer
    }];
    let refuses = async |button: &Button| {
        for offered in offered.clone() {
            its.offers(offered);
            let why = its.presses(button).await.unwrap_err().to_string();
            assert!(why.contains("changed since"), "{why}");
        }
        its.offers(toy(&json!({"say": true}), "2"));
    };
    refuses(&its.adds_with().await).await;
    assert_eq!(its.kept(), None);
    its.has(from(OLD, toy(&json!({"say": true}), "1")));
    let had = its.kept().unwrap().mark;
    refuses(&its.updates_with().await).await;
    assert_eq!(its.mark(), had);
}

#[tokio::test]
async fn one_that_replaces_another_is_asked_about_and_starts_as_a_new_one() {
    let its = Office::offering(toy(&json!({}), "meh's"));
    let mine = toy(&json!({"say": true}), "mine");
    its.keeps(mine.clone()).await.unwrap();
    let mark = its.offered().await.mark;
    let installation = || its.bench.gateway.index().state.installation(TOY);
    let before = installation();
    let presses = async |agrees_to: Option<String>| {
        let (extension, mark) = (TOY.to_owned(), mark.clone());
        let from = ExtensionFrom::Offer { extension, mark };
        let asked = AddExtension { from, agrees_to };
        let gateway = its.bench.gateway.clone();
        add_extension(gateway, its.caller(), asked).await
    };
    let another = presses(Some("nothing".to_owned())).await.unwrap().unwrap();
    assert_eq!((its.mark(), installation()), (mine.mark(), before.clone()));
    let question = another.now.asks.as_ref().unwrap();
    assert_eq!(
        (&*question.title, &*question.button),
        ("Replace Toy?", "Replace")
    );
    for _ in 0..2 {
        assert_eq!(its.presses(&another.now).await.unwrap(), None);
    }
    assert_eq!((its.mark(), its.is_on()), (mark.clone(), true));
    assert_ne!(installation(), before);
    assert_eq!(its.packages(), std::slice::from_ref(&mark));

    let after = installation();
    its.keeps(mine.clone()).await.unwrap();
    assert_eq!(its.mark(), mine.mark());
    assert_ne!(installation(), after, "it's from somewhere else");
    let after = installation();
    its.keeps(toy(&json!({}), "2")).await.unwrap();
    assert_eq!(installation(), after, "it's still yours");
}
