use super::*;
use crate::gateway::bench::acme::{Acme, package};
use meh_proto::id::ClickId;
use std::sync::Mutex;

const THINGS: &str = "https://acme.dev/things";
const CHANGED: &str = "that changed meanwhile. Look again";

fn that_writes() -> meh_proto::extension::Package {
    package(|its| {
        its["api"] = json!(3);
        its["settings_writes"] = json!(true);
    })
}

struct Shop {
    acme: Acme,
    did: Mutex<Vec<Did>>,
}

impl Shop {
    async fn opens() -> (Self, crate::gateway::bench::Bench) {
        let (acme, bench) = Acme::opens().await;
        acme.keeps(that_writes());
        acme.signs_in().await;
        acme.says(THINGS, 201, None, json!({"id": "7"}));
        let did = Mutex::default();
        (Self { acme, did }, bench)
    }

    fn asks(&self) -> WriteToAccount {
        let extension = self.acme.id;
        let state = self.acme.gateway.index().state;
        WriteToAccount {
            extension,
            drawn_for: self.acme.drawn_for(),
            mark: state.extensions[extension.as_str()].mark.clone(),
            click: ClickId::made_at(1),
            url: THINGS.to_owned(),
            body: json!({"name": "a"}),
        }
    }

    async fn writes(&self, asked: WriteToAccount) -> std::result::Result<Written, String> {
        let keeps = |did: &Did| self.did.lock().unwrap().push(did.clone());
        let wrote = write(&self.acme.gateway, asked, keeps);
        let wrote = meh_testing::soon(wrote).await;
        wrote.map_err(|error| error.to_string())
    }

    async fn why_not(&self, asked: WriteToAccount) -> String {
        let why = self.writes(asked).await.unwrap_err();
        assert!(self.acme.asked().is_empty(), "nothing is sent: {why}");
        why
    }

    fn did(&self) -> Vec<(String, Option<String>)> {
        let did = std::mem::take(&mut *self.did.lock().unwrap());
        did.into_iter().map(|it| (it.tool, it.error)).collect()
    }
}

fn answered(status: u16, json: Value) -> std::result::Result<Written, String> {
    Ok(Written::Answered { status, json })
}

fn may_have_worked(why: &str) -> std::result::Result<Written, String> {
    let why = why.to_owned();
    Ok(Written::MayHaveWorked { why })
}

#[tokio::test]
async fn it_sends_json_and_the_list_of_calls_has_the_host_and_path() {
    let (shop, _bench) = Shop::opens().await;
    let asked = WriteToAccount {
        url: format!("{THINGS}?secret=1"),
        ..shop.asks()
    };
    let said = json!({"you": "sent access-1"});
    shop.acme.says(&asked.url, 201, None, said);
    let clean = json!({"you": "sent •••"});
    assert_eq!(shop.writes(asked.clone()).await, answered(201, clean));
    assert_eq!(
        shop.acme.wrote(),
        [(asked.url.clone(), json!({"name": "a"}))]
    );
    assert_eq!(shop.did(), [("POST acme.dev/things".to_owned(), None)]);

    shop.acme.asked();
    let again = shop.why_not(asked).await;
    assert!(again.contains("one change"), "{again}");
    assert_eq!(shop.did(), []);
}

#[tokio::test]
async fn a_no_comes_with_what_the_service_says() {
    let (shop, _bench) = Shop::opens().await;
    for status in [302, 400, 403, 409] {
        shop.acme
            .says(THINGS, status, None, json!({"detail": "No"}));
        let no = shop.writes(shop.asks()).await;
        assert_eq!(no, answered(status, json!({"detail": "No"})));
        let (_, error) = shop.did().remove(0);
        assert_eq!(error, Some(format!("It answered {status}")));
    }
    shop.acme.says(THINGS, 404, None, "<html>");
    let no = shop.writes(shop.asks()).await;
    assert_eq!(no, answered(404, Value::Null));
}

#[tokio::test]
async fn a_sign_in_that_isnt_let_in_is_known_as_that() {
    let (shop, _bench) = Shop::opens().await;
    let can_come_back = || {
        let whose = Whose::Extension(shop.acme.id);
        let gateway = &shop.acme.gateway;
        gateway.with(|core| sign_ins::can_come_back(&core.view(), whose))
    };
    assert!(can_come_back());
    shop.acme.says(THINGS, 401, None, "");
    let no = shop.writes(shop.asks()).await;
    assert_eq!(no, answered(401, Value::Null));
    assert!(!can_come_back());
}

#[tokio::test]
async fn an_answer_that_cant_be_read_may_have_worked() {
    let (shop, _bench) = Shop::opens().await;
    let says = |status, body: &str| shop.acme.says(THINGS, status, None, body);
    says(201, "<html>");
    let odd = shop.writes(shop.asks()).await;
    assert_eq!(
        odd,
        may_have_worked("acme.dev answered with something else")
    );
    says(502, "{}");
    let odd = shop.writes(shop.asks()).await;
    assert_eq!(odd, may_have_worked("acme.dev answered 502"));
    says(201, &json!("x".repeat(LARGEST)).to_string());
    let large = shop.writes(shop.asks()).await;
    let more = "acme.dev answered with more than 2 MB";
    assert_eq!(large, may_have_worked(more));
    assert!(shop.did().iter().all(|(_, error)| error.is_some()));
    says(204, "");
    let nothing = shop.writes(shop.asks()).await;
    assert_eq!(nothing, answered(204, Value::Null));

    shop.acme.holds_its_answers();
    let late = async {
        shop.acme.asked();
        shop.acme.is_asked().await;
        meh_testing::passes(LONGEST).await;
    };
    let (slow, ()) = tokio::join!(shop.writes(shop.asks()), late);
    assert_eq!(slow, may_have_worked("acme.dev took too long"));
}

#[tokio::test]
async fn it_sends_nothing_that_wasnt_agreed_to() {
    let (shop, _bench) = Shop::opens().await;
    let to = |url: &str| WriteToAccount {
        url: url.to_owned(),
        ..shop.asks()
    };
    for url in [
        "https://evil.dev/",
        "http://acme.dev/",
        "https://acme.dev:8443/",
    ] {
        let why = shop.why_not(to(url)).await;
        assert!(why.contains("isn't one of the hosts"), "{url}: {why}");
    }
    let large = WriteToAccount {
        body: json!("x".repeat(WriteToAccount::LARGEST_BODY)),
        ..shop.asks()
    };
    assert!(shop.why_not(large).await.contains("64 KB"));

    let mut with_a_server = that_writes();
    let server =
        json!({"mcpServers": {"acme": {"type": "http", "url": "https://eu.acme.dev/mcp"}}});
    with_a_server
        .files
        .insert("mcp.json".to_owned(), server.to_string().into());
    shop.acme.keeps(with_a_server);
    let why = shop.why_not(to("https://eu.acme.dev/mcp")).await;
    assert!(why.contains("only for its server's tools"), "{why}");

    shop.acme.keeps(package(|_| ()));
    let why = shop.why_not(shop.asks()).await;
    assert!(why.contains("didn't say"), "{why}");
}

#[tokio::test]
async fn a_click_belongs_to_the_view_it_was_made_in() {
    let (shop, _bench) = Shop::opens().await;
    let old = shop.asks();
    shop.acme.signs_in().await;
    assert_eq!(shop.why_not(old).await, CHANGED);
    let old = shop.asks();
    shop.acme.turned(false);
    assert_eq!(shop.why_not(old.clone()).await, "it's turned off");
    shop.acme.turned(true);
    assert_eq!(shop.why_not(old).await, CHANGED);
    let old = shop.asks();
    let mut newer = that_writes();
    newer.code = "export default { newer: true };".into();
    shop.acme.keeps(newer);
    assert_eq!(shop.why_not(old).await, CHANGED);
    let old = shop.asks();
    shop.acme.signs_out().await;
    assert_eq!(shop.why_not(old).await, "sign in again");
}

#[tokio::test]
async fn an_answer_for_a_sign_in_thats_over_isnt_passed_on() {
    let (shop, _bench) = Shop::opens().await;
    shop.acme.holds_its_answers();
    let changes = async {
        shop.acme.is_asked().await;
        shop.acme.signs_in().await;
        shop.acme.answers_again();
    };
    let (wrote, ()) = tokio::join!(shop.writes(shop.asks()), changes);
    assert_eq!(wrote, may_have_worked(CHANGED));
}
