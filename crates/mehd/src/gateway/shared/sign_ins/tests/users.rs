use super::*;
use crate::gateway::bench::acme::Acme;

struct Before {
    acme: Acme,
    bench: Bench,
}

impl Before {
    async fn new() -> Self {
        let (acme, bench) = Acme::opens().await;
        acme.renews();
        acme.has_user_id(Some("7"));
        acme.signs_in().await;
        let its = Self { acme, bench };
        its.changes(|kept| drop(kept.remove("user_id").unwrap()));
        assert_eq!(its.knows(), is(None, "access-1"));
        its
    }

    fn changes(&self, change: impl FnOnce(&mut serde_json::Map<String, Value>)) {
        let whose = self.acme.id.into();
        let id = SecretId::SignIn { whose };
        let mut kept: Value = serde_json::from_str(&self.bench.holds(&id).unwrap()).unwrap();
        change(kept.as_object_mut().unwrap());
        self.bench.is_given(&id, &kept.to_string()).unwrap();
    }

    fn is_about_to_end(&self) {
        self.changes(|kept| kept["tokens"]["ends_ms"] = json!(now_ms() + 60_000));
    }

    fn knows(&self) -> (Option<String>, Option<String>) {
        let whose = self.acme.id.into();
        self.acme.gateway.with(|core| {
            let view = core.view();
            let token = token(&view.index().state, view.secrets(), whose);
            (user_id(&view, whose), token)
        })
    }

    async fn is_looked_after(&self) {
        self.acme
            .while_it_works(renew_now(&self.acme.gateway))
            .await;
    }
}

fn is(user: Option<&str>, token: &str) -> (Option<String>, Option<String>) {
    (user.map(str::to_owned), Some(token.to_owned()))
}

#[tokio::test]
async fn a_sign_in_from_before_says_whose_it_is_once_it_has_to_be_renewed_and_not_sooner() {
    let its = Before::new().await;
    its.is_looked_after().await;
    assert_eq!(its.knows(), is(None, "access-1"));

    its.is_about_to_end();
    its.is_looked_after().await;
    assert_eq!(its.knows(), is(Some("7"), "access-2"));

    its.acme.has_user_id(None);
    its.is_about_to_end();
    its.is_looked_after().await;
    assert_eq!(its.knows(), is(Some("7"), "access-3"), "it's still theirs");
}

#[tokio::test]
async fn somebody_is_who_the_service_says_and_only_without_an_id_who_has_that_address() {
    let its = Before::new().await;
    let since = || {
        let state = its.acme.gateway.index().state;
        state.accounts[&its.acme.id].since_ms
    };
    let began = since();
    let (dana, kim) = (Some("dana@acme.dev"), Some("kim@acme.dev"));
    its.acme.has_user_id(None);
    its.acme.signs_in_as(dana).await;
    let danas = since();
    assert_ne!(danas, began, "nobody knew who that was");
    for (id, who) in [(None, dana), (Some("7"), dana), (Some("7"), kim)] {
        its.acme.has_user_id(id);
        its.acme.signs_in_as(who).await;
        assert_eq!(since(), danas, "{id:?} {who:?}");
    }
    its.is_about_to_end();
    its.is_looked_after().await;
    assert_eq!(since(), danas);

    let of_the_session = || {
        let whose = its.acme.id.into();
        its.acme
            .gateway
            .with(|core| of(&core.view(), whose).unwrap().since_ms)
    };
    let dana_signed_in = of_the_session();
    its.acme.has_user_id(Some("8"));
    its.is_about_to_end();
    its.is_looked_after().await;
    let another = since();
    assert_ne!(of_the_session(), dana_signed_in, "nor for its skills");
    assert_ne!(another, danas, "it was renewed for somebody else");
    assert_eq!(its.knows().0.as_deref(), Some("8"));

    its.changes(|kept| drop(kept.remove("since_ms")));
    assert_eq!(of_the_session(), None);
    its.acme.has_user_id(Some("7"));
    its.is_about_to_end();
    its.is_looked_after().await;
    assert!(of_the_session().is_some(), "also one from before that");
    its.acme.has_user_id(Some("9"));
    its.acme.signs_in_as(kim).await;
    assert_ne!(since(), another, "the same address isn't the same person");
}
