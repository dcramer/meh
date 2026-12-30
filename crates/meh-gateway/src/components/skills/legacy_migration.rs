use super::{
    Sources,
    cache::Place,
    model::{AS_IT_WAS, Entry, Failed, InUse, Source, WITH_ITS_ACCOUNT},
    store,
};
use crate::{
    Result,
    base::{GatewayStorage, Tx},
    log_error,
};
use meh_daemon_common::{
    mcp::skills::{Resources, Served},
    packs::{
        LARGEST_WRITTEN, Pack, Packed, Saved,
        copy::{Copy, sum_of_all},
        listed::Version,
        sum_of,
    },
};
use meh_link::{
    build::unpack_at_most,
    pairing::Bytes,
    shared::{SkillOrigin, ToolOwner},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    sync::Arc,
};

pub const INTO_ONE_SYSTEM: &str = r#"
    INSERT INTO kept (kind, id, held)
        SELECT 'skills before', kind || ' ' || id, json FROM settings
            WHERE kind IN ('skills', 'agreed_skills', 'skills_set_aside');
    INSERT INTO kept (kind, id, held)
        SELECT 'skills before', 'in_use ' || id, held FROM kept WHERE kind = 'skills in use';
    DELETE FROM kept WHERE kind IN ('skills in use', 'skills');
    DELETE FROM settings WHERE kind IN ('agreed_skills', 'skills_set_aside');
    UPDATE settings SET json = json_set(json, '$.picked', json('{"only":[]}'))
        WHERE kind = 'skills' AND json_valid(json);"#;

const PACKS: &str = GatewayStorage::SKILLS_PACKS_NAME;
const CONNECTORS: &str = GatewayStorage::SKILLS_CONNECTORS_NAME;
const LOST: &str = "its approved copy was missing when meh was updated";
const SEVERAL: &str = "several versions of it were approved";
const WAS_CHANGED: &str = "it changed";

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Picked {
    All,
    Only(BTreeSet<String>),
}

#[derive(Deserialize)]
struct Picks {
    picked: Picked,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Repository {
    commit: String,
    sum: String,
    skills: BTreeMap<String, InRepository>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct InRepository {
    about: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Agreed {
    name: String,
    about: String,
    sums: BTreeSet<String>,
    changed_ms: Option<u64>,
}

#[derive(Deserialize)]
struct Whole {
    entry: Served,
    files: BTreeMap<String, Bytes>,
}

struct Before(Vec<(String, Value)>);

impl Before {
    fn all<K: std::str::FromStr + Ord, T: DeserializeOwned>(&self, kind: &str) -> BTreeMap<K, T> {
        let rows = self.0.iter().filter_map(|(key, held)| {
            let (its, id) = key.split_once(' ')?;
            (its == kind).then_some((id, held))
        });
        let read = rows.filter_map(|(id, held)| {
            let its = id.parse().ok().zip(T::deserialize(held).ok());
            if its.is_none() {
                tracing::warn!(kind, id, "couldn't read which skills were on");
            }
            its
        });
        read.collect()
    }
}

fn failed(why: &str) -> Entry {
    Entry {
        failed: Some(Failed {
            why: why.to_owned(),
            sum: String::new(),
        }),
        ..Entry::default()
    }
}

fn approved(
    root: &Path,
    from: &SkillOrigin,
    copy: &Copy,
    mark: &str,
    is: Version,
) -> io::Result<Entry> {
    let files = copy.sums();
    let sum = sum_of_all(&files);
    let written = Place::approved(from, &sum).write(root, copy)?;
    written.stays()?.leave_for_next_start();
    Ok(Entry {
        in_use: Some(InUse {
            is: Version { sum, files, ..is },
            mark: mark.to_owned(),
        }),
        ..Entry::default()
    })
}

fn of_repository(
    root: &Path,
    from: &SkillOrigin,
    picked: Picked,
    had: Repository,
) -> io::Result<Source> {
    let at = root.join(PACKS).join(&had.sum);
    let mut skills = match Saved::at(&at, |pack| Pack::read(pack, &had.sum)) {
        Saved::AsItWas(pack) => pack.skills,
        Saved::Differs | Saved::Lacks => BTreeMap::new(),
    };
    let (takes_all, only) = match picked {
        Picked::All => (true, None),
        Picked::Only(some) => (false, Some(some)),
    };
    let never_came = only.iter().flatten().filter(|_| had.sum.is_empty());
    let never_came = never_came.map(|name| (name.clone(), failed(LOST)));
    let mut entries: BTreeMap<_, _> = never_came.collect();
    for (name, its) in had.skills {
        if only.as_ref().is_some_and(|only| !only.contains(&name)) {
            continue;
        }
        let copy = skills.remove(&name).and_then(|files| Copy::of(files).ok());
        let is = Version {
            name: name.clone(),
            about: its.about,
            commit: Some(had.commit.clone()),
            ..Version::default()
        };
        let entry = match copy {
            Some(copy) => approved(root, from, &copy, AS_IT_WAS, is)?,
            None => failed(LOST),
        };
        entries.insert(name, entry);
    }
    Ok(Source {
        takes_all,
        entries,
        ..Source::default()
    })
}

impl Whole {
    fn read(written: &[u8], sum: &str) -> io::Result<Copy> {
        let its: Self = serde_json::from_slice(&unpack_at_most(written, LARGEST_WRITTEN)?)?;
        let another = || io::Error::other("it isn't the version that was approved");
        let Resources::Fixed(all) = &its.entry.resources else {
            return Err(another());
        };
        let mut all: Vec<_> = all.iter().collect();
        all.sort();
        let listed = (&its.entry.uri, &its.entry.frontmatter, all);
        if sum_of(&serde_json::to_vec(&listed)?) != sum {
            return Err(another());
        }
        let sums = its.entry.sums();
        let files = its.files.into_iter().map(|(path, content)| {
            let file = Packed {
                is_program: false,
                content,
            };
            (path, file)
        });
        let copy = Copy::of(files.collect())?;
        match sums.as_ref() == Some(&copy.sums()) {
            true => Ok(copy),
            false => Err(another()),
        }
    }
}

fn of_a_connector(root: &Path, whose: ToolOwner, its: Agreed, mark: &str) -> io::Result<Entry> {
    if its.changed_ms.is_some() {
        return Ok(failed(WAS_CHANGED));
    }
    let mut sums = its.sums.iter();
    let (Some(sum), None) = (sums.next(), sums.next()) else {
        return Ok(failed(SEVERAL));
    };
    let kept_as = sum_of(format!("{whose}/{sum}").as_bytes());
    let at = root.join(CONNECTORS).join(kept_as);
    let Saved::AsItWas(copy) = Saved::at(&at, |written| Whole::read(written, sum)) else {
        return Ok(failed(LOST));
    };
    let is = Version {
        name: its.name,
        about: its.about,
        ..Version::default()
    };
    approved(root, &SkillOrigin::Connector(whose), &copy, mark, is)
}

pub(super) fn take_over(tx: &Tx, storage: &GatewayStorage) -> Result<()> {
    let before = Before(store::from_before(tx)?);
    if before.0.is_empty() {
        forget_files(storage);
        return Ok(());
    }
    let root = storage.skills_root();
    let mut all = Sources::new();
    let mut in_use = before.all::<String, Repository>("in_use");
    for (repository, Picks { picked }) in before.all("skills") {
        let had = in_use.remove(&repository).unwrap_or_default();
        let from = SkillOrigin::Repository(repository);
        let source = of_repository(&root, &from, picked, had)?;
        all.insert(from, Arc::new(source));
    }
    let agreed = [
        ("agreed_skills", AS_IT_WAS),
        ("skills_set_aside", WITH_ITS_ACCOUNT),
    ];
    for (kind, mark) in agreed {
        for (whose, skills) in before.all::<ToolOwner, BTreeMap<String, Agreed>>(kind) {
            let source = all.entry(SkillOrigin::Connector(whose)).or_default();
            for (uri, its) in skills {
                if source.entries.contains_key(&uri) {
                    continue;
                }
                let entry = of_a_connector(&root, whose, its, mark)?;
                Arc::make_mut(source).entries.insert(uri, entry);
            }
        }
    }
    store::put(tx, &Sources::new(), &all)?;
    Ok(store::forgets_before(tx)?)
}

fn forget_files(storage: &GatewayStorage) {
    if storage.is_on_trial() {
        return;
    }
    let root = storage.skills_root();
    for folder in [PACKS, CONNECTORS] {
        match fs::remove_dir_all(root.join(folder)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            gone => drop(log_error("couldn't remove old copies of skills", gone)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::db::begin;
    use meh_daemon_common::{
        mcp::skills::tests::{REFUNDS, refunds},
        packs::{copy::tests::files, sum_of},
    };
    use meh_link::build::pack;
    use rusqlite::Connection;
    use serde_json::json;

    const REFUNDS_AT: &str = "skill://refunds/SKILL.md";
    const NEVER_KEPT: &str = "0";

    struct Before {
        home: meh_testing::TestDir,
        db: Connection,
    }

    impl Before {
        fn new() -> Self {
            let db = Connection::open_in_memory().unwrap();
            let tables = "CREATE TABLE settings (kind TEXT, id TEXT, json TEXT);
                CREATE TABLE kept (kind TEXT, id TEXT, held TEXT, PRIMARY KEY (kind, id));";
            db.execute_batch(tables).unwrap();
            let home = meh_testing::TestDir::new();
            Self { home, db }
        }

        fn sets(&self, kind: &str, id: &str, held: &Value) {
            let add = "INSERT INTO settings VALUES (?1, ?2, ?3)";
            self.db.execute(add, [kind, id, &held.to_string()]).unwrap();
        }

        fn saves(&self, folder: &str, name: &str, written: &[u8]) {
            let folder = self.home.join("skills").join(folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(name), written).unwrap();
        }

        fn shares(&self, repository: &str, picked: &Value, skills: &[&str], has_its_pack: bool) {
            self.sets(
                "skills",
                repository,
                &json!({"picked": picked, "group": "Work"}),
            );
            let its = skills.iter().map(|name| {
                let its = files(&[("SKILL.md", name, false), ("go.sh", "echo hi", true)]);
                ((*name).to_owned(), its)
            });
            let skills_in_it = its.collect();
            let (sum, written) = Pack {
                skills: skills_in_it,
            }
            .written()
            .unwrap();
            if has_its_pack {
                self.saves(PACKS, &sum, &written);
            }
            let about = |name: &&str| ((*name).to_owned(), json!({"about": name, "sum": "1"}));
            let all: BTreeMap<_, _> = skills.iter().map(about).collect();
            let held = json!({"commit": "c1", "sum": sum, "is_yours": true, "skills": all});
            let add = "INSERT INTO kept VALUES (?1, ?2, ?3)";
            for kind in ["skills in use", "skills"] {
                self.db
                    .execute(add, [kind, repository, &held.to_string()])
                    .unwrap();
            }
        }

        fn takes_over(&self) -> Sources {
            self.db.execute_batch(INTO_ONE_SYSTEM).unwrap();
            self.starts()
        }

        fn starts(&self) -> Sources {
            let tx = begin(&self.db).unwrap();
            take_over(&tx, &GatewayStorage::new(&self.home)).unwrap();
            let all = store::sources(&tx).unwrap();
            tx.commit().unwrap();
            all
        }

        fn is_kept(&self, from: &SkillOrigin, is: &Version) -> bool {
            let place = Place::approved(from, &is.sum);
            matches!(place.read(&self.home.join("skills")), Saved::AsItWas(_))
        }
    }

    fn from(repository: &str) -> SkillOrigin {
        SkillOrigin::Repository(repository.to_owned())
    }

    fn whys(source: &Source) -> Vec<(&str, Option<&str>)> {
        let all = source.entries.iter();
        all.map(|(id, its)| (id.as_str(), its.failed.as_ref().map(|its| &*its.why)))
            .collect()
    }

    #[test]
    fn what_was_on_in_a_repository_stays_on_and_nothing_is_trusted() {
        let before = Before::new();
        before.shares(
            "acme/skills",
            &json!({"only": ["ship"]}),
            &["ship", "tidy"],
            true,
        );
        before.shares("acme/all", &json!("all"), &["ship", "tidy"], true);
        let all = before.takes_over();
        let some = &all[&from("acme/skills")];
        assert_eq!(whys(some), [("ship", None)], "tidy was off");
        assert!(!some.takes_all && !some.is_trusted, "not even one of yours");
        let is = &some.entries["ship"].in_use.as_ref().unwrap().is;
        assert_eq!((&*is.about, is.commit.as_deref()), ("ship", Some("c1")));
        assert!(is.files["go.sh"].is_program);
        assert!(before.is_kept(&from("acme/skills"), is));
        let every = &all[&from("acme/all")];
        assert_eq!(whys(every), [("ship", None), ("tidy", None)]);
        assert!(every.takes_all && !every.is_trusted);

        let mut now = (**some).clone();
        now.was_from("7");
        now.is_now_from("7".into());
        assert!(now.is_on("ship"), "wherever it's from today");
        let settings = "SELECT json FROM settings WHERE id = 'acme/skills'";
        let settings: String = before.db.query_row(settings, [], |row| row.get(0)).unwrap();
        let settings: Value = serde_json::from_str(&settings).unwrap();
        assert_eq!(settings, json!({"picked": {"only": []}, "group": "Work"}));
    }

    #[test]
    fn one_whose_files_are_missing_waits_for_a_review() {
        let before = Before::new();
        before.shares("acme/skills", &json!("all"), &["ship"], false);
        let mut source = (*before.takes_over()[&from("acme/skills")]).clone();
        assert_eq!(whys(&source), [("ship", Some(LOST))]);
        source.was_from("7");
        source.is_now_from("7".into());
        assert!(!source.is_on("ship"));
    }

    #[test]
    fn one_that_never_came_before_the_update_isnt_forgotten() {
        let before = Before::new();
        let picked = json!({"picked": {"only": ["ship"]}});
        before.sets("skills", "acme/skills", &picked);
        let source = &before.takes_over()[&from("acme/skills")];
        assert_eq!(whys(source), [("ship", Some(LOST))]);
    }

    fn whole(served: &Value, files: &Value) -> (String, Vec<u8>) {
        let its: Served = Served::read(served.clone()).unwrap();
        let Resources::Fixed(all) = &its.resources else {
            panic!("it lists its files");
        };
        let mut all: Vec<_> = all.iter().collect();
        all.sort();
        let sum = sum_of(&serde_json::to_vec(&(&its.uri, &its.frontmatter, all)).unwrap());
        let written = json!({"entry": served, "files": files}).to_string();
        (sum, pack(written.as_bytes()).unwrap())
    }

    #[test]
    fn what_was_agreed_to_of_a_connector_stays_on_only_if_its_copy_is_that_version() {
        let whose = ToolOwner::from(meh_proto::id::ConnectorId::made_at(1));
        let served = refunds("skill://refunds");
        let as_kept = |text: &str| serde_json::to_value(Bytes(text.as_bytes().to_vec())).unwrap();
        let its_files = json!({"SKILL.md": as_kept(REFUNDS), "more/a b.md": as_kept("More.")});
        let (sum, written) = whole(&served, &its_files);
        let others = json!({"SKILL.md": as_kept(REFUNDS), "more/a b.md": as_kept("Else.")});
        let (_, damaged) = whole(&served, &others);
        let agreed = |sums: &[&str], changed_ms: Option<u64>| json!({"name": "refunds", "about": "How to", "sums": sums, "changed_ms": changed_ms});
        let kept_as = sum_of(format!("{}/{sum}", whose).as_bytes());
        for (its, copy, why) in [
            (agreed(&[&sum], None), Some(&written), None),
            (agreed(&[&sum], None), Some(&damaged), Some(LOST)),
            (agreed(&[&sum], None), None, Some(LOST)),
            (
                agreed(&[&sum, NEVER_KEPT], None),
                Some(&written),
                Some(SEVERAL),
            ),
            (agreed(&[&sum], Some(5)), Some(&written), Some(WAS_CHANGED)),
        ] {
            for (kind, comes_back) in [("agreed_skills", true), ("skills_set_aside", false)] {
                let before = Before::new();
                if let Some(copy) = copy {
                    before.saves(CONNECTORS, &kept_as, copy);
                }
                before.sets(kind, &whose.to_string(), &json!({REFUNDS_AT: its}));
                let all = before.takes_over();
                let from = SkillOrigin::Connector(whose);
                let mut source = (*all[&from]).clone();
                assert_eq!(whys(&source), [(REFUNDS_AT, why)], "{kind}");
                assert!(!source.is_trusted && !source.takes_all);
                if let Some(in_use) = &source.entries[REFUNDS_AT].in_use {
                    let its = [
                        ("SKILL.md", REFUNDS, false),
                        ("more/a b.md", "More.", false),
                    ];
                    let its = Copy::of(files(&its)).unwrap();
                    assert_eq!(in_use.is.sum, sum_of_all(&its.sums()), "as it's listed now");
                    assert!(before.is_kept(&from, &in_use.is));
                }
                source.was_from("signed in");
                source.is_now_from("signed in".into());
                let is_on = why.is_none() && comes_back;
                assert_eq!(source.is_on(REFUNDS_AT), is_on, "{kind} {why:?}");
                let left = "SELECT count(*) FROM settings";
                let left: u32 = before.db.query_row(left, [], |row| row.get(0)).unwrap();
                assert_eq!(left, 0);
            }
        }
    }

    #[test]
    fn it_happens_once_and_the_old_files_stay_while_an_update_is_on_trial() {
        let before = Before::new();
        before.shares("acme/skills", &json!("all"), &["ship"], true);
        let all = before.takes_over();
        let kept = "SELECT group_concat(DISTINCT kind) FROM kept";
        let kept: String = before.db.query_row(kept, [], |row| row.get(0)).unwrap();
        assert_eq!(kept, "skill source");
        let packs = before.home.join("skills").join(PACKS);
        assert!(packs.exists(), "nothing is saved until all of it is");
        let updates = before.home.join("updates");
        let trial = json!({"from": "0.1.0", "to": meh_link::release::Version::own().to_string(),
            "starts": 1, "agents": []});
        fs::create_dir(&updates).unwrap();
        fs::write(updates.join("trial.json"), trial.to_string()).unwrap();
        let storage = GatewayStorage::new(&before.home);
        forget_files(&storage);
        assert!(packs.exists(), "the one before may still need them");
        fs::remove_dir_all(updates).unwrap();
        for _ in 0..2 {
            forget_files(&storage);
            assert!(!packs.exists());
        }
        assert_eq!(before.starts(), all);
    }
}
