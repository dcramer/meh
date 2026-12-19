use super::{
    super::{
        STEPS, Store,
        from_changes::{
            self,
            tests::{OLD, what_the_old_one_came_to},
        },
        open,
    },
    *,
};
use crate::{
    home::Home,
    migrate,
    update::trial::{self, Trial},
};
use meh_link::{release::Version, shared::State};
use std::{
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
};

const IN_USE: [&str; 7] = [
    "github",
    "codex-key-4f2a",
    "codex-chatgpt-oaiapp_1",
    "project/01HF7YAT01QN14DTRC7VZ7R8MM/TOKEN",
    "project/01HF7YAT01QN14DTRC7VZ7R8MM/OTHER",
    "connector/01HF7YAT02EQHHP8JDZZR03DFK/KEY",
    "sign-in/01HF7YAT02EQHHP8JDZZR03DFK",
];
const WITH_IT: usize = 14;
const FULL: &str = "MEH_TEST_WITH_A_FULL_DISK";
const OPENS: &str = "opens";
const GOES_BACK: &str = "goes back";

fn secrets() -> BTreeMap<String, String> {
    let of = |name: &str| (name.to_owned(), format!("hush-{name}"));
    IN_USE.into_iter().map(of).collect()
}

struct House {
    _folder: meh_testing::Folder,
    home: Home,
}

impl House {
    fn empty() -> Self {
        let folder = meh_testing::Folder::new();
        let home = Home(folder.to_path_buf());
        Self {
            _folder: folder,
            home,
        }
    }

    fn old() -> Self {
        Self::with(&secrets())
    }

    fn with(secrets: &BTreeMap<String, String>) -> Self {
        let house = Self::empty();
        let db = Connection::open(house.database()).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.execute_batch(OLD).unwrap();
        let text = serde_json::to_vec(secrets).unwrap();
        fs::write(house.file(FILE), text).unwrap();
        fs::write(house.file("mehd"), "the old one").unwrap();
        trial::begin(&house.home, &house.file("mehd"), Version::own(), None).unwrap();
        fs::write(house.file("mehd"), "the new one").unwrap();
        house
    }

    fn as_a_stop_leaves_it(&self) -> Self {
        fn copy(from: &Path, to: &Path) {
            for entry in fs::read_dir(from).unwrap().flatten() {
                let to = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    fs::create_dir(&to).unwrap();
                    copy(&entry.path(), &to);
                } else {
                    fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        let left = Self::empty();
        copy(&self.home.0, &left.home.0);
        left
    }

    fn file(&self, name: &str) -> PathBuf {
        self.home.0.join(name)
    }

    fn database(&self) -> PathBuf {
        self.file("gateway.db")
    }

    fn goes_back(&self) -> io::Result<()> {
        let trial = Trial::resume(&self.home).unwrap();
        trial.give_up(&self.home, &self.file("mehd"), "crashed")
    }

    fn all_is_there(&self, secrets: &BTreeMap<String, String>, at: &str) {
        let store = Store::open(&self.database()).unwrap();
        assert_eq!(store.settings().unwrap().state(), &before(), "{at}");
        let kept = store.secrets().unwrap();
        for (name, value) in secrets {
            assert_eq!(kept.called(name).unwrap().reveal(), value, "{at}");
        }
        assert_eq!(count(&store.durable.0, "secrets"), secrets.len(), "{at}");
        assert!(!self.file(FILE).exists(), "{at}");
        let log = fs::metadata(self.file("gateway.db-wal")).unwrap();
        assert_eq!(log.len(), 0, "{at}");
        for half_made in ["updates/gateway.partial", "updates/secrets.partial"] {
            assert!(!self.file(half_made).exists(), "{at}: {half_made}");
        }
        self.is_private(at);
    }

    fn the_old_one_reads_it(&self, secrets: &BTreeMap<String, String>, at: &str) {
        let file = fs::read(self.file(FILE)).unwrap();
        let held: BTreeMap<String, String> = serde_json::from_slice(&file).unwrap();
        assert_eq!(held, *secrets, "{at}");
        let db = Connection::open(self.database()).unwrap();
        let version: i64 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 12, "{at}");
        assert_eq!(install(&db), install(&old_database()), "{at}");
        assert_eq!(changes(&db), changes(&old_database()), "{at}");
        assert_eq!(fs::read(self.file("mehd")).unwrap(), b"the old one");
        assert_eq!(Trial::resume(&self.home), None);
    }

    fn is_private(&self, at: &str) {
        let kept = self.file(&format!("updates/before-{}", Version::own()));
        let kept = fs::read_dir(kept).into_iter().flatten().flatten();
        let own = fs::read_dir(&self.home.0).unwrap().flatten();
        for entry in kept.chain(own) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_ours = name.starts_with("gateway.") || name.starts_with("secrets.");
            if is_ours && name != FILE {
                let mode = entry.metadata().unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "{at}: {name}");
            }
        }
    }
}

fn old_database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(OLD).unwrap();
    db
}

fn before() -> State {
    what_the_old_one_came_to()
}

fn install(db: &Connection) -> String {
    let its = db.query_row("SELECT id FROM install", [], |row| row.get(0));
    its.unwrap()
}

fn changes(db: &Connection) -> Vec<(String, String, Vec<u8>)> {
    let mut all = db.prepare("SELECT * FROM changes").unwrap();
    let all = all.query_map([], |row| row.try_into()).unwrap();
    all.map(Result::unwrap).collect()
}

fn count(db: &Connection, table: &str) -> usize {
    let count = format!("SELECT count(*) FROM {table}");
    let count: i64 = db.query_row(&count, [], |row| row.get(0)).unwrap();
    count as usize
}

fn each_stop() -> Vec<(&'static str, House)> {
    let house = House::old();
    let (home, path) = (&house.home, house.database());
    let mut stops = vec![];
    let mut stop = |at| stops.push((at, house.as_a_stop_leaves_it()));
    let half = |name: &str| fs::write(house.file(name), "half of").unwrap();
    stop("before anything");

    let mut db = open(&path, "FULL").unwrap();
    db.pragma_update(None, "cache_size", 1).unwrap();
    stop("once it's open");
    half("updates/gateway.partial");
    stop("while the database is copied");
    let in_the_way = house.file("updates/secrets.partial");
    fs::create_dir(&in_the_way).unwrap();
    trial::back_up(&db, &path).unwrap_err();
    fs::remove_dir(&in_the_way).unwrap();
    stop("before the secrets are copied");
    half("updates/secrets.partial");
    stop("while the secrets are copied");
    trial::back_up(&db, &path).unwrap();
    stop("once both are copied");

    let tx = db.transaction().unwrap();
    from_changes::step(&tx).unwrap();
    stop("between the steps");
    step(&tx).unwrap();
    for later in &STEPS[WITH_IT..] {
        match later {
            migrate::Step::Sql(sql) => tx.execute_batch(sql).unwrap(),
            migrate::Step::Code(step) => step(&tx).unwrap(),
        }
    }
    tx.pragma_update(None, "user_version", STEPS.len() as i64)
        .unwrap();
    stop("before the steps are kept");
    tx.commit().unwrap();
    stop("once the steps are kept");
    forget(&path).unwrap();
    stop("once the file is gone");
    drop(db);
    stop("before the log is emptied");
    drop(Store::open(&home.0.join("gateway.db")).unwrap());
    stop("once all of it is done");
    stops
}

#[test]
fn wherever_it_stops_it_goes_on_with_everything() {
    for (at, house) in each_stop() {
        house.all_is_there(&secrets(), at);
        house.all_is_there(&secrets(), at);
    }
}

#[test]
fn wherever_it_stops_the_last_version_gets_everything_back() {
    for (at, house) in each_stop() {
        house.goes_back().unwrap();
        house.the_old_one_reads_it(&secrets(), at);
        let (own, home) = (house.file("mehd"), &house.home);
        trial::begin(home, &own, Version::own(), None).unwrap();
        house.all_is_there(&secrets(), "updated again");
    }
}

#[test]
fn going_back_works_after_a_move_settled_on_trial() {
    let house = House::old();
    let own = meh_proto::id::DeviceId::made_at(1);
    let from = meh_proto::id::DeviceId::made_at(9);
    let config = serde_json::json!({
        "device": own,
        "name": "atlas",
        "taken": { "from": from, "name_before": "atlas", "started": true },
    });
    fs::write(house.file("meh.json"), config.to_string()).unwrap();
    let key = meh_link::keys::DeviceKey::generate();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _in = runtime.enter();
    let gateway = crate::gateway::Gateway::open(&house.home.0, own, key, "atlas").unwrap();
    let pending = crate::config::Config::load(&house.home).unwrap();
    assert!(pending.taken.is_some());
    assert!(trial::is_on(&house.home));
    let kept = house.file(&format!("updates/before-{}/gateway.db", Version::own()));
    assert!(kept.exists());
    crate::moving::moving_out::settle(&gateway, from, true).unwrap();
    let settled = crate::config::Config::load(&house.home).unwrap();
    assert_eq!(settled.taken, None);
    drop(gateway);
    assert!(kept.exists());
    house.goes_back().unwrap();
    house.the_old_one_reads_it(&secrets(), "after a move settled");
    assert!(!kept.exists());
}

#[test]
fn going_back_works_after_being_off_for_a_week() {
    let house = House::old();
    drop(Store::open(&house.database()).unwrap());
    let kept = house.file(&format!("updates/before-{}", Version::own()));
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 24 * 3600);
    fs::File::open(&kept)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    trial::tidy(&house.home);
    house.goes_back().unwrap();
    house.the_old_one_reads_it(&secrets(), "after a week");
}

#[test]
fn what_waited_for_an_update_to_work_is_forgotten_then() {
    for stops_before_its_done in [false, true] {
        let house = House::old();
        drop(Store::open(&house.database()).unwrap());
        let kept = house.file(&format!("updates/before-{}", Version::own()));
        trial::forget_gateway_once_it_works(&house.home);
        trial::tidy(&house.home);
        assert!(kept.join(FILE).exists() && kept.join("gateway.db").exists());
        if stops_before_its_done {
            fs::remove_file(house.file("updates/trial.json")).unwrap();
            trial::tidy(&house.home);
        } else {
            let trial = trial::Trial::resume(&house.home).unwrap();
            trial.pass(&house.home);
        }
        assert!(!kept.join(FILE).exists() && !kept.join("gateway.db").exists());
        assert!(!house.file("updates/forget-the-gateway").exists());
    }
}

#[test]
fn secrets_without_their_database_are_put_aside_and_come_back() {
    let house = House::old();
    let held = fs::read(house.file(FILE)).unwrap();
    fs::remove_file(house.database()).unwrap();
    for _ in 0..2 {
        let own = Store::open(&house.database()).unwrap();
        assert_eq!(count(&own.durable.0, "secrets"), 0);
        assert!(!house.file(FILE).exists());
    }
    let kept = house.file(&format!("updates/before-{}/{FILE}", Version::own()));
    assert_eq!(fs::read(kept).unwrap(), held);
    house.goes_back().unwrap();
    assert_eq!(fs::read(house.file(FILE)).unwrap(), held);
}

#[test]
fn the_old_one_opens_what_a_missing_database_leaves() {
    let house = House::old();
    fs::remove_file(house.database()).unwrap();
    drop(Store::open(&house.database()).unwrap());
    house.goes_back().unwrap();
    let version: i64 = Connection::open(house.database())
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert!(version <= 12, "the old one can't open version {version}");
}

#[test]
fn an_update_that_went_back_leaves_no_copy_of_the_keys() {
    let house = House::old();
    drop(Store::open(&house.database()).unwrap());
    house.goes_back().unwrap();
    let kept = house.file(&format!("updates/before-{}", Version::own()));
    assert!(!kept.join(FILE).exists());
}

#[test]
fn an_update_that_ran_out_of_room_leaves_no_half_copy() {
    let house = House::old();
    let kept = house.file(&format!("updates/before-{}", Version::own()));
    fs::create_dir_all(kept.join(FILE)).unwrap();
    assert!(Store::open(&house.database()).is_err());
    fs::remove_dir(kept.join(FILE)).unwrap();
    house.goes_back().unwrap();
    assert!(!house.file("updates/secrets.partial").exists());
}

#[test]
fn going_back_after_a_while_takes_back_what_was_changed_since() {
    for (at, house) in each_stop() {
        let store = Store::open(&house.database()).unwrap();
        let change = "UPDATE secrets SET value = 'newer'; DELETE FROM settings";
        store.durable.0.execute_batch(change).unwrap();
        let crashed = house.as_a_stop_leaves_it();
        crashed.goes_back().unwrap();
        crashed.the_old_one_reads_it(&secrets(), at);
    }
}

#[test]
fn stopping_while_it_goes_back_only_delays_that() {
    let house = House::old();
    drop(Store::open(&house.database()).unwrap());
    let in_the_way = house.file("gateway.new");
    let kept = house.file(&format!("updates/before-{}", Version::own()));

    fs::create_dir(&in_the_way).unwrap();
    house.goes_back().unwrap_err();
    fs::remove_dir(&in_the_way).unwrap();
    assert!(!house.file(FILE).exists(), "all of it or nothing");
    let resumed = Trial::resume(&house.home).unwrap();
    assert_eq!(resumed.is_hopeless().as_deref(), Some("crashed"));
    let not_begun = house.as_a_stop_leaves_it();
    not_begun.all_is_there(&secrets(), "it still has it all");

    fs::copy(kept.join(FILE), house.file(FILE)).unwrap();
    let only_secrets = house.as_a_stop_leaves_it();
    only_secrets.all_is_there(&secrets(), "the file is there again");
    fs::copy(kept.join("gateway.db"), house.database()).unwrap();
    let before_the_program = house.as_a_stop_leaves_it();
    for (at, house) in [
        ("before it began", not_begun),
        ("with only the secrets", only_secrets),
        ("before the program", before_the_program),
    ] {
        house.goes_back().unwrap();
        house.the_old_one_reads_it(&secrets(), at);
    }
}

#[test]
fn a_damaged_file_stops_it_and_a_missing_one_doesnt() {
    let house = House::old();
    fs::write(house.file(FILE), r#"{"github": "hush-"#).unwrap();
    let Err(error) = Store::open(&house.database()) else {
        panic!("it can't go on without them");
    };
    let error = error.to_string();
    assert!(error.contains("secrets.json is damaged"), "{error}");
    assert!(!error.contains("hush"), "{error}");
    let db = Connection::open(house.database()).unwrap();
    assert_eq!(changes(&db), changes(&old_database()));
    assert!(house.file(FILE).exists());

    let house = House::old();
    fs::remove_file(house.file(FILE)).unwrap();
    house.all_is_there(&BTreeMap::new(), "it never had any");
    house.goes_back().unwrap();
    assert!(!house.file(FILE).exists());
}

fn with_little_room(house: &House, blocks: u32, does: &str) -> bool {
    let own = std::env::current_exe().unwrap();
    let limited = format!("trap '' XFSZ; ulimit -f {blocks}; exec \"$0\" --exact \"$1\"");
    let mut run = Command::new("sh");
    let name = "gateway::store::from_file::tests::with_a_full_disk";
    run.args(["-c", &limited]).arg(own).arg(name);
    run.env(FULL, does).env("HOME", &house.home.0);
    run.stdout(Stdio::null()).stderr(Stdio::null());
    run.status().unwrap().success()
}

#[test]
fn with_a_full_disk() {
    let Ok(does) = std::env::var(FULL) else {
        return;
    };
    let home = Home(std::env::home_dir().unwrap());
    if does == OPENS {
        Store::open(&home.0.join("gateway.db")).map(drop).unwrap();
    } else {
        let trial = Trial::resume(&home).unwrap();
        trial
            .give_up(&home, &home.0.join("mehd"), "crashed")
            .unwrap();
    }
}

#[test]
fn a_full_disk_costs_nothing_whenever_it_fills_up() {
    let mut secrets = secrets();
    secrets.insert("codex-chatgpt-oaiapp_1".into(), "hush".repeat(50_000));
    let sizes = || (0..14).map(|step| 1 << step).chain([1 << 20]);
    let mut opened = vec![];
    for blocks in sizes() {
        let house = House::with(&secrets);
        let fits = with_little_room(&house, blocks, OPENS);
        opened.push(fits);
        let at = format!("opened with {blocks}, which fits: {fits}");
        assert!(fits || house.file(FILE).exists(), "{at}");
        house.as_a_stop_leaves_it().all_is_there(&secrets, &at);
        house.goes_back().unwrap();
        house.the_old_one_reads_it(&secrets, &at);
    }
    let mut went_back = vec![];
    for blocks in sizes() {
        let house = House::with(&secrets);
        drop(Store::open(&house.database()).unwrap());
        let fits = with_little_room(&house, blocks, GOES_BACK);
        went_back.push(fits);
        let at = format!("went back with {blocks}, which fits: {fits}");
        if !fits {
            house.as_a_stop_leaves_it().all_is_there(&secrets, &at);
            house.goes_back().unwrap();
        }
        house.the_old_one_reads_it(&secrets, &at);
    }
    for all in [opened, went_back] {
        let refused = all.iter().take_while(|fits| !**fits).count();
        assert!((5..14).contains(&refused), "{all:?}");
        assert!(all[refused..].iter().all(|fits| *fits), "{all:?}");
    }
}
