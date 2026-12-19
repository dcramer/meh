use super::{
    super::db::{begin, open},
    *,
};

struct Kept {
    _folder: meh_testing::Folder,
    db: Connection,
}

impl Kept {
    fn new() -> Self {
        let folder = meh_testing::Folder::new();
        let db = open(&folder.join("gateway.db"), "FULL").unwrap();
        db.execute_batch(TABLES).unwrap();
        db.execute_batch(ENDING).unwrap();
        Self {
            _folder: folder,
            db,
        }
    }

    fn save(&self, held: &mut Secrets, work: impl FnOnce(&mut StagedSecrets)) -> Changed {
        let tx = begin(&self.db).unwrap();
        let mut staged = StagedSecrets::new(held, 7);
        work(&mut staged);
        let changed = staged.write(&tx).unwrap();
        tx.commit().unwrap();
        let again = Changed {
            held: changed.held.clone(),
            nobodys: changed.nobodys.clone(),
            ending: changed.ending.clone(),
            takes_away: changed.takes_away,
        };
        held.take(changed);
        let kept = Secrets::load(&self.db).unwrap();
        assert_eq!(
            (kept.held, kept.ending),
            (held.held.clone(), held.ending.clone())
        );
        again
    }

    fn row(&self, name: &str) -> (String, Option<i64>, Option<String>) {
        let row = "SELECT value, since_ms, given FROM secrets WHERE name = ?1";
        let its = self.db.query_row(row, [name], |row| row.try_into());
        its.unwrap()
    }
}

fn token() -> SecretId {
    SecretId::Project {
        project: "0000000001KXSXT57Z82XJAVFB".parse().unwrap(),
        name: "TOKEN".into(),
    }
}

#[test]
fn each_has_the_name_its_kept_under() {
    let project: ProjectId = "0000000001KXSXT57Z82XJAVFB".parse().unwrap();
    let connector = ConnectorId::made_at(2);
    let profile = ProfileId::made_at(3);
    let name = "TOKEN".to_owned();
    let account = "acme".to_owned();
    let all = [
        (SecretId::GitHub, "github".to_owned()),
        (SecretId::Key { profile }, format!("key/{profile}")),
        (SecretId::ChatGpt { account }, chatgpt_name("acme")),
        (token(), format!("project/{project}/TOKEN")),
        (
            SecretId::Connector { connector, name },
            connector_secret(connector, "TOKEN"),
        ),
        (SecretId::SignIn { connector }, connector_sign_in(connector)),
    ];
    for (id, name) in all {
        assert_eq!(id.to_string(), name);
    }
}

#[test]
fn it_says_since_when_and_who_gave_it_also_once_its_renewed() {
    let kept = Kept::new();
    let mut held = Secrets::default();
    let device = DeviceId::made_at(3);
    let changed = kept.save(&mut held, |staged| {
        staged
            .set(&SecretId::GitHub, "one".into(), Some(Given::ByYou))
            .unwrap();
        staged
            .set(&token(), "two".into(), Some(Given::From(device)))
            .unwrap();
    });
    assert!(!changed.took_any_away());
    assert_eq!(
        kept.row("github"),
        ("one".into(), Some(7), Some("you".into()))
    );
    let its = (Some(7), Some(device.to_string()));
    let name = token().to_string();
    assert_eq!(kept.row(&name), ("two".into(), its.0, its.1.clone()));

    let changed = kept.save(&mut held, |staged| {
        staged.now_ms = 99;
        staged.renew(&name, "three".into());
        staged.renew("no longer there", "four".into());
    });
    assert!(changed.took_any_away(), "the one before has to go");
    assert_eq!(kept.row(&name), ("three".into(), its.0, its.1));
    assert_eq!(held.called("no longer there"), None);
}

#[test]
fn one_from_the_file_has_no_date_and_nobodys_name() {
    let kept = Kept::new();
    kept.db
        .execute(
            "INSERT INTO secrets (name, value) VALUES ('github', 'it')",
            [],
        )
        .unwrap();
    let mut held = Secrets::load(&kept.db).unwrap();
    assert_eq!(held.get(&SecretId::GitHub).unwrap().reveal(), "it");
    kept.save(&mut held, |staged| {
        staged.renew("github", "renewed".into());
    });
    assert_eq!(kept.row("github"), ("renewed".into(), None, None));
}

#[test]
fn one_nobody_names_waits_in_memory_and_goes_once_nothing_names_it() {
    let kept = Kept::new();
    let mut held = Secrets::default();
    let name = token().to_string();
    kept.save(&mut held, |staged| {
        staged
            .set_once_its_named(&token(), "it".into(), None)
            .unwrap();
        staged.keep_only(|_| false);
    });
    assert!(held.waits(&name));
    assert_eq!(held.called(&name), None);

    kept.save(&mut held, |staged| staged.keep_only(|named| named == name));
    assert!(!held.waits(&name));
    assert_eq!(held.called(&name).unwrap().reveal(), "it");

    let tx = begin(&kept.db).unwrap();
    let mut staged = StagedSecrets::new(&held, 9);
    staged.keep_only(|_| false);
    let changed = staged.write(&tx).unwrap();
    tx.commit().unwrap();
    assert!(changed.took_any_away());
    held.take(changed);
    assert_eq!(held, Secrets::load(&kept.db).unwrap());
}

#[test]
fn one_set_and_removed_in_a_save_was_never_there() {
    let kept = Kept::new();
    let mut held = Secrets::default();
    let changed = kept.save(&mut held, |staged| {
        staged.set(&token(), "it".into(), None).unwrap();
        assert!(staged.differs());
        staged.remove(&token());
        assert_eq!(staged.get(&token()), None);
        assert!(!staged.differs());
    });
    assert!(!changed.took_any_away());
}

#[test]
fn one_thats_too_long_is_refused_without_saying_it() {
    let held = Secrets::default();
    let mut staged = StagedSecrets::new(&held, 7);
    staged.set(&token(), "k".repeat(LONGEST), None).unwrap();
    let error = staged.set(&token(), "k".repeat(LONGEST + 1), None);
    let error = error.unwrap_err();
    assert!(matches!(error, StoreError::TooLong));
    assert!(!format!("{error} {error:?}").contains("kkk"));
}

#[test]
fn printing_them_never_says_one() {
    let kept = Kept::new();
    let mut held = Secrets::default();
    kept.save(&mut held, |staged| {
        staged.set(&token(), "sk-hush".into(), None).unwrap();
        staged
            .set_once_its_named(&SecretId::GitHub, "sk-hush".into(), None)
            .unwrap();
    });
    let shown = format!("{held:?} {:?}", held.get(&token()));
    assert!(
        shown.contains("a secret") && !shown.contains("sk-hush"),
        "{shown}"
    );
}

#[test]
fn a_sign_in_thats_gone_waits_to_be_ended_but_not_one_thats_renewed() {
    let kept = Kept::new();
    let mut held = Secrets::default();
    let connector = ConnectorId::made_at(2);
    let id = SecretId::SignIn { connector };
    let to_end = |held: &Secrets| {
        let all = held.to_end().values();
        let all = all.map(|its| (its.name.clone(), its.value.reveal().to_owned()));
        all.collect::<Vec<_>>()
    };
    let its = |values: &[&str]| {
        let named = values.iter().map(|value| (id.to_string(), (*value).into()));
        named.collect::<Vec<(String, String)>>()
    };
    kept.save(&mut held, |staged| {
        staged.set(&id, "one".into(), None).unwrap();
        staged.set(&token(), "key".into(), None).unwrap();
    });
    kept.save(&mut held, |staged| {
        staged.renew(&id.to_string(), "two".into());
        staged.set(&token(), "another".into(), None).unwrap();
        staged.remove(&token());
    });
    assert_eq!(to_end(&held), its(&[]));
    let changed = kept.save(&mut held, |staged| {
        staged.set(&id, "three".into(), None).unwrap();
        assert!(staged.remove(&id).is_some());
        assert_eq!(staged.remove(&id), None);
        staged.must_end(&id, "four".into());
    });
    assert!(changed.took_any_away());
    assert_eq!(to_end(&held), its(&["two", "three", "four"]));

    kept.save(&mut held, |staged| {
        staged.set(&id, "five".into(), None).unwrap()
    });
    kept.save(&mut held, |staged| staged.keep_only(|_| false));
    assert_eq!(to_end(&held), its(&["two", "three", "four", "five"]));
    assert_eq!(held.get(&id), None);

    let first = *held.to_end().keys().next().unwrap();
    let changed = kept.save(&mut held, |staged| {
        staged.has_ended(first);
        assert!(staged.differs());
    });
    assert!(changed.took_any_away());
    assert_eq!(to_end(&held), its(&["three", "four", "five"]));
    let printed = format!("{held:?}");
    assert!(!printed.contains("three"), "{printed}");
}

#[test]
fn a_chatgpt_sign_in_ends_once_its_gone_but_not_when_you_sign_in_again() {
    let kept = Kept::new();
    let mut held = Secrets::default();
    let id = SecretId::ChatGpt {
        account: "one".into(),
    };
    for value in ["one", "two"] {
        kept.save(&mut held, |staged| {
            staged.set(&id, value.into(), None).unwrap();
        });
    }
    assert!(held.to_end().is_empty(), "it's the same sign-in");
    kept.save(&mut held, |staged| staged.keep_only(|_| false));
    let to_end: Vec<_> = held.to_end().values().collect();
    let [its] = to_end[..] else {
        panic!("{to_end:?}")
    };
    assert_eq!((&*its.name, its.value.reveal()), (&*id.to_string(), "two"));
}
