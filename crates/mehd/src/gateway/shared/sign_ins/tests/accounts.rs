use super::*;
use crate::gateway::{bench::on_the_internet, store::Store};
use axum::{
    extract::Request,
    response::{IntoResponse, Response},
};
use meh_daemon_common::internet::Internet;
use meh_link::api::{extensions::KeepExtension, settings::Change};
use meh_proto::extension::{ExtensionId, Package};
use rusqlite::Connection;

const ID: &str = "own:acme";

#[derive(Clone, Default)]
struct Acme {
    asked: Arc<Mutex<Vec<BTreeMap<String, String>>>>,
    granted: Arc<Mutex<usize>>,
    sends_on: Arc<Mutex<bool>>,
}

impl Acme {
    async fn starts(&self) -> Internet {
        let acme = self.clone();
        on_the_internet(move |to: String, request: Request| {
            let acme = acme.clone();
            async move {
                let body = axum::body::to_bytes(request.into_body(), 9999).await;
                acme.answers(&to, &fields(str::from_utf8(&body.unwrap()).unwrap()))
            }
        })
        .await
    }

    fn answers(&self, to: &str, said: &BTreeMap<String, String>) -> Response {
        self.asked.lock().unwrap().push(said.clone());
        if *self.sends_on.lock().unwrap() {
            let to = [("location", "https://acme.dev/elsewhere")];
            return (StatusCode::TEMPORARY_REDIRECT, to).into_response();
        }
        assert_eq!(to, "acme.dev/token");
        if said["grant_type"] == "refresh_token" && said.contains_key("scope") {
            return (StatusCode::BAD_REQUEST, "invalid_request").into_response();
        }
        let mut number = self.granted.lock().unwrap();
        *number += 1;
        Json(json!({
            "access_token": format!("access-{number}"),
            "refresh_token": format!("refresh-{number}"),
            "expires_in": 60,
            "scope": "org:read",
            "user": {"id": "1", "name": "Dana", "email": "dana@acme.dev"},
        }))
        .into_response()
    }

    fn asked(&self) -> Vec<BTreeMap<String, String>> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

fn manifest(change: impl FnOnce(&mut Value)) -> Package {
    let mut account = json!({
        "authorize": "https://acme.dev/authorize",
        "token": "https://acme.dev/token",
        "client": "c1",
        "scopes": ["org:read"],
        "hosts": {"acme.dev": "Bearer"},
    });
    change(&mut account);
    let ours = json!({"api": 11, "name": "Acme", "account": account});
    let all = json!({"name": "acme", "extensions": {"tools.meh": ours}});
    Package::new(all.to_string(), "")
}

struct Shop {
    office: Office,
    acme: Acme,
    whose: Whose,
}

impl Shop {
    async fn new() -> Self {
        let acme = Acme::default();
        let bench = Bench::on(acme.starts().await);
        let laptop = Laptop::joins(&bench.gateway);
        let service = Service::start().await;
        let office = Office {
            bench,
            laptop,
            service,
        };
        let whose = ID.parse::<ExtensionId>().unwrap().into();
        let its = Self {
            office,
            acme,
            whose,
        };
        its.keeps(manifest(|_| ()));
        its
    }

    fn keeps(&self, package: Package) {
        let extension = ID.to_owned();
        let keeps = KeepExtension {
            extension,
            package,
            source: None,
        };
        self.office.bench.gateway.set(keeps).unwrap();
    }

    async fn starts(&self) -> url::Url {
        let asked = StartSignIn {
            connector: self.whose,
            redirect: REDIRECT.into(),
        };
        let gateway = self.office.bench.gateway.clone();
        let started = start(gateway, self.office.caller(), asked).await;
        started.unwrap().url.parse().unwrap()
    }

    async fn finishes(&self, url: &url::Url) -> Result<()> {
        let state = url.query_pairs().find(|(name, _)| name == "state");
        let asked = FinishSignIn {
            connector: self.whose,
            back: Hidden(format!(
                "{REDIRECT}?code=the-code&state={}",
                state.unwrap().1
            )),
        };
        let gateway = self.office.bench.gateway.clone();
        let finishes = finish(gateway, self.office.caller(), asked, |_, _, _| ());
        meh_testing::soon(finishes).await
    }

    async fn signs_in(&self) {
        let url = self.starts().await;
        self.finishes(&url).await.unwrap();
        self.acme.asked();
    }

    fn token(&self) -> Option<String> {
        self.token_at(&self.office.bench.gateway)
    }

    fn token_at(&self, gateway: &Gateway) -> Option<String> {
        gateway.with(|core| {
            let view = core.view();
            token(&view.index().state, view.secrets(), self.whose)
        })
    }

    fn holds(&self) -> bool {
        let whose = self.whose;
        self.office
            .bench
            .holds(&SecretId::SignIn { whose })
            .is_some()
    }

    fn rows(&self) -> Vec<(String, String)> {
        let database = self.database();
        let mut all = database
            .prepare(
                "SELECT 'row', id FROM settings WHERE kind = 'account'
                 UNION ALL SELECT 'secret', name FROM secrets",
            )
            .unwrap();
        let all = all.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        all.unwrap().map(std::result::Result::unwrap).collect()
    }

    fn removal(&self) -> Change {
        let extension = ID.to_owned();
        Change::RemoveExtension { extension }
    }

    fn removes(&self) {
        self.office.bench.gateway.set(self.removal()).unwrap();
    }

    fn is_unreadable(&self, is_it: bool) {
        let off = if is_it { "'of later'" } else { "json('false')" };
        let sql =
            format!("UPDATE settings SET json = json_set(json, '$.off', {off}) WHERE id = ?1");
        self.database().execute(&sql, [ID]).unwrap();
    }

    fn database(&self) -> Connection {
        Connection::open(self.office.bench.database()).unwrap()
    }

    fn may_still_be_live(&self) -> bool {
        let gateway = &self.office.bench.gateway;
        gateway.with(|core| may_still_be_live(&core.view()).contains(&self.whose))
    }
}

#[tokio::test]
async fn its_file_says_where_to_sign_in_and_nobody_is_asked_first() {
    let shop = Shop::new().await;
    let _works = shop.office.works();
    let url = shop.starts().await;
    assert!(shop.acme.asked().is_empty());
    let said: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
    assert!(url.as_str().starts_with("https://acme.dev/authorize?"));
    for (name, value) in [
        ("client_id", "c1"),
        ("response_type", "code"),
        ("scope", "org:read"),
        ("code_challenge_method", "S256"),
        ("redirect_uri", REDIRECT),
    ] {
        assert_eq!(said[name], value);
    }
    assert!(!said.contains_key("resource"), "it's not only for tools");

    shop.finishes(&url).await.unwrap();
    let asked = shop.acme.asked();
    assert_eq!(asked.len(), 1);
    let sent: Vec<_> = asked[0].keys().map(String::as_str).collect();
    let all = [
        "client_id",
        "code",
        "code_verifier",
        "grant_type",
        "redirect_uri",
    ];
    assert_eq!(sent, all);
    assert_eq!(shop.token().as_deref(), Some("access-1"));
    let who = shop.office.bench.gateway.with(|core| {
        let its = of(&core.view(), shop.whose).unwrap();
        (its.who, its.scopes)
    });
    assert_eq!(who, (Some("dana@acme.dev".into()), vec!["org:read".into()]));
    let audited = shop.office.bench.audited();
    assert_eq!(audited.last().unwrap(), "signed in to Acme");
    let row = |kind: &str, id: &str| (kind.to_owned(), id.to_owned());
    let its = [row("row", ID), row("secret", "account/own:acme")];
    assert_eq!(shop.rows(), its);
}

#[tokio::test]
async fn it_renews_and_never_follows_where_its_sent_on_to() {
    let shop = Shop::new().await;
    let _works = shop.office.works();
    shop.signs_in().await;
    renew_now(&shop.office.bench.gateway).await;
    let asked = shop.acme.asked();
    assert_eq!(asked[0]["refresh_token"], "refresh-1");
    assert!(!asked[0].contains_key("resource"));
    let renewed = shop.token();
    assert!(renewed.is_some() && renewed.as_deref() != Some("access-1"));

    *shop.acme.sends_on.lock().unwrap() = true;
    renew_now(&shop.office.bench.gateway).await;
    assert_eq!(shop.acme.asked().len(), 1);
    assert_eq!(shop.token(), renewed);
}

#[tokio::test]
async fn it_ends_when_its_file_says_another_account() {
    let shop = Shop::new().await;
    let _works = shop.office.works();
    shop.signs_in().await;
    shop.acme.asked();
    shop.keeps(manifest(|_| ()));
    assert!(shop.token().is_some());

    shop.keeps(manifest(|its| {
        its["hosts"]["eu.acme.dev"] = "Bearer".into();
    }));
    assert_eq!(shop.token(), None);
    assert!(!shop.holds() && shop.rows().is_empty());
    let left = async || shop.may_still_be_live();
    meh_testing::until(left, |is_live| *is_live).await;
    assert!(shop.acme.asked().is_empty(), "nobody can end it there");
}

#[tokio::test]
async fn it_goes_when_you_sign_out_or_remove_the_extension() {
    let shop = Shop::new().await;
    let _works = shop.office.works();
    let gateway = &shop.office.bench.gateway;
    shop.signs_in().await;
    let asked = SignOut {
        connector: shop.whose,
    };
    let out = sign_out(gateway.clone(), shop.office.caller(), asked, |_, _| ());
    assert!(meh_testing::soon(out).await.unwrap().may_still_be_live);
    assert!(!shop.holds() && shop.rows().is_empty());

    shop.signs_in().await;
    let off = Change::TurnExtension {
        extension: ID.to_owned(),
        on: false,
    };
    gateway.set(off).unwrap();
    assert!(!shop.holds() && shop.rows().is_empty());
    let asked = StartSignIn {
        connector: shop.whose,
        redirect: REDIRECT.into(),
    };
    let caller = shop.office.caller();
    let started = start(gateway.clone(), caller, asked).await;
    assert!(started.is_err(), "nobody signs in to one that's off");
    let on = Change::TurnExtension {
        extension: ID.to_owned(),
        on: true,
    };
    gateway.set(on).unwrap();
    let url = shop.starts().await;
    shop.removes();
    assert!(!shop.holds() && shop.rows().is_empty());
    shop.finishes(&url).await.unwrap_err();
    assert!(!shop.holds() && shop.rows().is_empty());
}

#[tokio::test]
async fn a_meh_that_cant_read_its_row_or_its_extension_leaves_it() {
    for kinds in [vec!["account"], vec!["account", "extension"]] {
        let shop = Shop::new().await;
        let works = shop.office.works();
        shop.signs_in().await;
        works.abort();
        let token = shop.token();
        let renames = |from: &str, to: &str| {
            let database = shop.database();
            for kind in &kinds {
                let rename = "UPDATE settings SET kind = ?2 WHERE kind = ?1 AND id = ?3";
                let names = [format!("{kind}{from}"), format!("{kind}{to}"), ID.into()];
                database.execute(rename, names).unwrap();
            }
        };
        renames("", "-of-later");
        let older = shop.office.bench.opened_again();
        let (id, name) = (connector(), "Tracker".to_owned());
        let server = shop.office.service.server(None);
        older.set(Adds::Connector { id, name, server }).unwrap();
        renames("-of-later", "");
        let again = shop.office.bench.opened_again();
        assert_eq!(shop.token_at(&again), token);
        let kept = Store::open(&shop.office.bench.database()).unwrap();
        let whose = shop.whose;
        let kept = kept.secrets().unwrap();
        assert!(kept.get(&SecretId::SignIn { whose }).is_some());
    }
}

#[tokio::test]
async fn one_that_0_2_0_stored_is_there_before_and_after_its_extension_has_the_new_shape() {
    let shop = Shop::new().await;
    let works = shop.office.works();
    shop.signs_in().await;
    works.abort();
    let token = shop.token();
    assert!(token.is_some());

    let who = r#"{"url": "https://acme.dev/me", "at": "/login"}"#;
    let account = json!({
        "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
        "client": "c1", "scopes": ["org:read"], "hosts": {"acme.dev": "Bearer"},
        "who": serde_json::from_str::<Value>(who).unwrap(),
    });
    let old = json!({"api": 3, "name": "Acme", "account": account, "settings": true});
    let old = json!({"name": "acme", "extensions": {"tools.meh": old}});
    let database = shop.database();
    let older_session = "UPDATE secrets SET value = json_set(value, '$.made_for.who', json(?1))
                     WHERE name = 'account/own:acme'";
    assert_eq!(database.execute(older_session, [who]).unwrap(), 1);
    let rewrite = "UPDATE settings SET json = json_set(json, '$.package.manifest', ?1)
                    WHERE kind = 'extension' AND id = ?2";
    let kept = database.execute(rewrite, [old.to_string(), ID.to_owned()]);
    assert_eq!(kept.unwrap(), 1);

    let again = shop.office.bench.opened_again();
    assert_eq!(shop.token_at(&again), token);
    let extension = ID.to_owned();
    let package = manifest(|its| {
        its["who"] = json!({"url": "https://acme.dev/me", "pointer": "/login"});
    });
    again
        .set(KeepExtension {
            extension,
            package,
            source: None,
        })
        .unwrap();
    assert_eq!(shop.token_at(&again), token, "it's the same account");
}

#[tokio::test]
async fn it_isnt_for_one_that_was_added_again_meanwhile() {
    let shop = Shop::new().await;
    let _works = shop.office.works();
    let url = shop.starts().await;
    shop.removes();
    shop.keeps(manifest(|_| ()));
    let why = shop.finishes(&url).await.unwrap_err();
    assert!(why.to_string().contains("was removed"), "{why}");
    assert!(shop.token().is_none() && !shop.holds() && shop.rows().is_empty());
    let left = async || shop.may_still_be_live();
    meh_testing::until(left, |is_live| *is_live).await;

    shop.signs_in().await;
    let token = shop.token();
    assert!(token.is_some());
    let again = shop.office.bench.opened_again();
    assert_eq!(shop.token_at(&again), token);
}

#[tokio::test]
async fn it_goes_at_the_start_if_an_older_meh_removed_the_extension() {
    for is_added_again in [false, true] {
        let shop = Shop::new().await;
        let works = shop.office.works();
        shop.signs_in().await;
        works.abort();
        shop.database()
            .execute_batch(
                "CREATE TABLE row AS SELECT * FROM settings WHERE kind = 'account';
                 CREATE TABLE secret AS SELECT * FROM secrets;",
            )
            .unwrap();
        shop.removes();
        if is_added_again {
            shop.keeps(manifest(|_| ()));
        }
        shop.database()
            .execute_batch(
                "INSERT INTO settings SELECT * FROM row; INSERT INTO secrets SELECT * FROM secret;",
            )
            .unwrap();
        assert_eq!(shop.rows().len(), 2);
        let again = shop.office.bench.opened_again();
        assert_eq!(shop.token_at(&again), None);
        assert!(shop.rows().is_empty(), "{:?}", shop.rows());
    }
}

#[tokio::test]
async fn it_stays_but_isnt_used_while_the_extension_cant_be_read() {
    let shop = Shop::new().await;
    let works = shop.office.works();
    shop.signs_in().await;
    works.abort();
    let token = shop.token();
    let was: String = shop
        .database()
        .query_row(
            "SELECT json FROM settings WHERE kind = 'extension' AND id = ?1",
            [ID],
            |row| row.get(0),
        )
        .unwrap();
    let writes = |json: &str| {
        let write = "UPDATE settings SET json = ?2 WHERE kind = 'extension' AND id = ?1";
        shop.database().execute(write, [ID, json]).unwrap();
    };
    writes(r#"{"package": "of later"}"#);
    let older = shop.office.bench.opened_again();
    let works = tokio::spawn(older.clone().works());
    renew_now(&older).await;
    works.abort();
    assert!(shop.token_at(&older).is_none() && shop.acme.asked().is_empty());
    writes(&was);
    let again = shop.office.bench.opened_again();
    assert_eq!(shop.token_at(&again), token);
}

#[tokio::test]
async fn an_older_meh_leaves_that_you_signed_out_and_what_may_still_be_live() {
    let shop = Shop::new().await;
    let _works = shop.office.works();
    shop.signs_in().await;
    let connector = shop.whose;
    let gateway = shop.office.bench.gateway.clone();
    let out = sign_out(
        gateway,
        shop.office.caller(),
        SignOut { connector },
        |_, _| (),
    );
    assert!(meh_testing::soon(out).await.unwrap().may_still_be_live);
    let kinds: Vec<String> = {
        let database = shop.database();
        let mut all = database
            .prepare("SELECT kind FROM kept WHERE id = ?1 ORDER BY kind")
            .unwrap();
        let all = all.query_map([ID], |row| row.get(0)).unwrap();
        all.map(std::result::Result::unwrap).collect()
    };
    let its = ["signed_out_account", "still_open_account"];
    assert_eq!(kinds, its, "it reads and drops the rest");
    let is_known = |gateway: &Gateway| {
        gateway.with(|core| {
            let view = core.view();
            let is_out = view.mine::<State>().is_signed_out(connector);
            (is_out, may_still_be_live(&view).contains(&connector))
        })
    };
    let again = shop.office.bench.opened_again();
    assert_eq!(is_known(&again), (true, true));
    shop.is_unreadable(true);
    let older = shop.office.bench.opened_again();
    let (id, name) = (super::connector(), "Tracker".to_owned());
    let server = shop.office.service.server(None);
    older.set(Adds::Connector { id, name, server }).unwrap();
    shop.is_unreadable(false);
    let again = shop.office.bench.opened_again();
    assert_eq!(is_known(&again), (true, true));
    again.set(shop.removal()).unwrap();
    assert_eq!(is_known(&again), (false, false));
}

#[tokio::test]
async fn signing_out_clears_remembered_prompt_projects() {
    use meh_proto::id::ProjectId;

    let shop = Shop::new().await;
    let _works = shop.office.works();
    let project = ProjectId::made_at(1);
    shop.office
        .bench
        .gateway
        .set(crate::gateway::bench::project(project, "api"))
        .unwrap();
    shop.signs_in().await;
    let extension: ExtensionId = ID.parse().unwrap();
    let prompt_source = shop
        .office
        .bench
        .gateway
        .index()
        .state
        .prompt_source(extension, "acme/api".into())
        .expect("prompt source");
    shop.office
        .bench
        .gateway
        .core()
        .save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                assert!(state.remember_prompt_project(&prompt_source, project));
                Ok(())
            })
        })
        .unwrap();
    let state = shop.office.bench.gateway.index().state;
    assert_eq!(state.prompt_project(extension, "acme/api"), Some(project));
    let reopened = shop.office.bench.opened_again().index().state;
    assert_eq!(
        reopened.prompt_project(extension, "acme/api"),
        Some(project)
    );

    let out = sign_out(
        shop.office.bench.gateway.clone(),
        shop.office.caller(),
        SignOut {
            connector: shop.whose,
        },
        |_, _| (),
    );
    meh_testing::soon(out).await.unwrap();
    let after = shop.office.bench.gateway.index().state;
    assert!(after.prompt_projects.is_empty());
    assert_eq!(after.prompt_project(extension, "acme/api"), None);
    let reopened = shop.office.bench.opened_again().index().state;
    assert!(reopened.prompt_projects.is_empty());
}
