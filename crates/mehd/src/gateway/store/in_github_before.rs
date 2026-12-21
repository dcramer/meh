use super::{STEPS, Store, open};
use crate::{
    gateway::{
        Apps, Elsewhere, Gateway, Keep, While,
        base::secrets::SecretId,
        bench::opened,
        shared::{github::whose, sign_ins::App},
    },
    home::Home,
    internet::Internet,
    migrate::migrate,
    update::trial::{self, Trial},
};
use meh_link::{api::GitHub, keys::DeviceKey, release::Version, shared::GITHUB};
use meh_proto::id::DeviceId;
use rusqlite::{Connection, OptionalExtension as _};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

const BEFORE: usize = 29;
const SINCE_MS: i64 = 1_790_000_000_000;

struct Office {
    folder: meh_testing::Folder,
    key: DeviceKey,
}

fn session(change: impl FnOnce(&mut Value)) -> String {
    let mut session = json!({
        "who": "dana", "access": "gho-1", "refresh": "ghr-1", "ends_ms": u64::MAX / 2,
    });
    change(&mut session);
    session.to_string()
}

impl Office {
    fn with(github: Option<&str>) -> Self {
        let its = Self {
            folder: meh_testing::Folder::new(),
            key: DeviceKey::generate(),
        };
        let mut db = open(&its.database(), "FULL").unwrap();
        migrate(&mut db, None, &STEPS[..BEFORE]).unwrap();
        let add = "INSERT INTO secrets (name, value, since_ms, given) VALUES (?1, ?2, ?3, 'you')";
        if let Some(github) = github {
            db.execute(add, (GITHUB, github, SINCE_MS)).unwrap();
        }
        its
    }

    fn database(&self) -> PathBuf {
        self.folder.join("gateway.db")
    }

    fn opened(&self, app: Option<&str>) -> Gateway {
        let apps = Apps {
            github: app.and_then(App::read),
            ..Apps::default()
        };
        let world = Elsewhere {
            apps,
            internet: Internet::nowhere(),
            ..Elsewhere::usual()
        };
        opened(&self.folder, DeviceId::made_at(1), self.key.clone(), world)
    }

    fn holds(&self, name: &str) -> Option<String> {
        let db = Connection::open(self.database()).unwrap();
        let one = "SELECT value FROM secrets WHERE name = ?1";
        let its = db.query_row(one, [name], |row| row.get(0));
        its.optional().unwrap()
    }
}

#[test]
fn whoever_was_signed_in_to_github_stays_signed_in_whatever_the_build_can_do() {
    let office = Office::with(Some(&session(|_| ())));
    for app in [None, Some("one its-secret"), Some("two its-secret")] {
        let gateway = office.opened(app);
        let index = gateway.index();
        let account = GitHub {
            who: Some("dana".into()),
            is_over: false,
            cannot_sign_in: app.is_none(),
        };
        assert_eq!(index.github, account);
        assert_eq!(gateway.github_token().unwrap().0, "gho-1");
        let is_in = index.state.accounts[&GITHUB.parse().unwrap()].since_ms;
        assert_eq!(is_in, SINCE_MS as u64);
        assert_eq!(office.holds(GITHUB), None, "it's in one place");
        let kept = office.holds("account/github").unwrap();
        assert!(!kept.contains("its-secret") && !kept.contains("one"));
    }
}

#[test]
fn github_ships_whatever_number_of_your_own_you_have() {
    let office = Office::with(Some(&session(|_| ())));
    let gateway = office.opened(None);
    let kept = gateway.index().state.extensions[GITHUB].clone();
    let own = (0..500).map(|number| (format!("own:its-{number}"), kept.clone()));
    let own: Vec<_> = own.collect();
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                state.extensions.remove(GITHUB);
                state.extensions.extend(own);
                Ok(())
            })
        })
    });
    saved.unwrap();
    drop(gateway);
    let gateway = office.opened(None);
    assert!(gateway.index().state.extensions.contains_key(GITHUB));
    assert_eq!(gateway.github_token().unwrap().0, "gho-1");
}

#[test]
fn one_that_ran_out_says_so_and_one_that_cant_be_read_is_gone() {
    let over = Office::with(Some(&session(|its| its["is_over"] = json!(true))));
    let gateway = over.opened(Some("one its-secret"));
    let account = gateway.index().github;
    assert_eq!(account.who.as_deref(), Some("dana"));
    assert!(account.is_over && gateway.github_token().is_none());
    let settings = gateway.index().state;
    assert!(settings.has_expired(GITHUB.parse().unwrap()));
    assert!(!over.holds("account/github").unwrap().contains("gho-1"));

    let for_good = session(|its| {
        its["refresh"] = Value::Null;
        its["ends_ms"] = Value::Null;
    });
    let for_good = Office::with(Some(&for_good)).opened(None);
    assert_eq!(for_good.github_token().unwrap().0, "gho-1");

    for left in [None, Some("not a session")] {
        let nobody = Office::with(left);
        let gateway = nobody.opened(Some("one its-secret"));
        assert_eq!(gateway.index().github, GitHub::default());
        assert!(gateway.index().state.accounts.is_empty());
        assert_eq!(nobody.holds(GITHUB), None);
        assert_eq!(nobody.holds("account/github"), None);
    }
}

#[test]
fn an_update_that_goes_back_finds_the_session_where_it_was() {
    let before = session(|_| ());
    let office = Office::with(Some(&before));
    let home = Home(office.folder.to_path_buf());
    let own = office.folder.join("mehd");
    fs::write(&own, "the old one").unwrap();
    trial::begin(&home, &own, Version::own(), "its sum").unwrap();
    fs::write(&own, "the new one").unwrap();
    let gateway = office.opened(Some("one its-secret"));
    assert_eq!(gateway.github_token().unwrap().0, "gho-1");
    drop(gateway);

    let trial = Trial::resume(&home).unwrap();
    trial.give_up(&home, &own, "crashed").unwrap();
    assert_eq!(fs::read(&own).unwrap(), b"the old one");
    assert_eq!(office.holds(GITHUB), Some(before));
    assert_eq!(office.holds("account/github"), None);

    let store = Store::open(&office.database()).unwrap();
    let secrets = store.secrets().unwrap();
    assert!(secrets.get(&SecretId::SignIn { whose: whose() }).is_some());
}
