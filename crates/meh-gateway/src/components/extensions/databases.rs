use crate::{
    Result, Step, View,
    shared::{
        account::{changed_meanwhile, refused},
        sign_ins,
    },
};
use meh_daemon_common::private;
use meh_extension_db::{
    Cancellation, DbError, ExtensionDb, MigrationStep, RenderBudget, remove_db_files,
};
use meh_extensions::DbAsk;
use meh_link::shared::ToolOwner;
use meh_proto::extension::{ExtensionId, Migration, Package, ours_in};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
};

const FOLDER: &str = "extension-dbs";
const MAX_OPEN_DBS: usize = 32;

pub fn folder(home: &Path) -> PathBuf {
    home.join(FOLDER)
}

pub fn delete_all(home: &Path) {
    let dir = folder(home);
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                let _ = remove_db_files(&path);
            }
        }
    }
    let _ = private::remove_if_there(&dir);
}

#[derive(Debug, thiserror::Error)]
pub enum PoolError {
    #[error("that changed meanwhile. Look again")]
    Stale,
    #[error("sign in again")]
    Revoked,
    #[error(transparent)]
    Db(#[from] DbError),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DbKey {
    pub extension: ExtensionId,
    pub installation: String,
    pub scope: String,
}

impl DbKey {
    pub fn account(extension: ExtensionId, installation: String, generation: String) -> Self {
        Self {
            extension,
            installation,
            scope: format!("account:{generation}"),
        }
    }

    pub fn filename(&self) -> String {
        format!(
            "{}.db",
            sha256_hex(&format!(
                "{}\0{}\0{}",
                self.extension, self.installation, self.scope
            ))
        )
    }

    pub fn path_in(&self, home: &Path) -> PathBuf {
        folder(home).join(self.filename())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountDbAccess {
    pub extension: ExtensionId,
    pub installation: String,
    pub generation: String,
    pub package_mark: String,
}

impl AccountDbAccess {
    pub fn key(&self) -> DbKey {
        DbKey::account(
            self.extension,
            self.installation.clone(),
            self.generation.clone(),
        )
    }
}

fn sha256_hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    digest
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

fn generation_hash(
    since_ms: u64,
    user_id: Option<&str>,
    who: Option<&str>,
    scopes: &[String],
) -> String {
    let sorted: BTreeSet<&str> = scopes.iter().map(String::as_str).collect();
    sha256_hex(&json!((since_ms, user_id, who, sorted)).to_string())
}

pub fn account_db_access(view: &View, id: ExtensionId) -> Result<AccountDbAccess> {
    view.still_works()?;
    let state = &view.index().state;
    let kept = state
        .extensions
        .get(id.as_str())
        .filter(|_| state.has_on(id.as_str()))
        .ok_or_else(|| refused("it was removed"))?;
    let ours = ours_in(&kept.manifest).map_err(refused)?;
    if !ours.scopes.database {
        return Err(refused(
            "it didn't say in plugin.json that it does that: scopes.database",
        ));
    }
    if !state.is_signed_in(id) || state.has_expired(id) {
        return Err(refused("sign in again"));
    }
    let account = state
        .accounts
        .get(&id)
        .ok_or_else(|| refused("sign in again"))?;
    let sign_in = sign_ins::of(view, ToolOwner::Extension(id))
        .filter(|its| !its.is_over)
        .ok_or_else(|| refused("sign in again"))?;
    let user_id = sign_ins::user_id(view, ToolOwner::Extension(id));
    let installation = state.installation(id.as_str()).unwrap_or_default();
    let generation = generation_hash(
        account.since_ms,
        user_id.as_deref(),
        sign_in.who.as_deref(),
        &sign_in.scopes,
    );
    Ok(AccountDbAccess {
        extension: id,
        installation,
        generation,
        package_mark: kept.mark.clone(),
    })
}

pub fn validate_account_db_access(view: &View, expected: &AccountDbAccess) -> Result<()> {
    let now = account_db_access(view, expected.extension)?;
    if now != *expected {
        return Err(changed_meanwhile());
    }
    Ok(())
}

pub fn live_revisions_from_view(view: &View) -> BTreeMap<DbKey, String> {
    let state = &view.index().state;
    let mut live = BTreeMap::new();
    for id in state.accounts.keys().copied() {
        if let Ok(access) = account_db_access(view, id) {
            live.insert(access.key(), access.package_mark);
        }
    }
    live
}

pub fn live_revisions_from_step(step: &mut Step) -> BTreeMap<DbKey, String> {
    let accounts: Vec<_> = {
        let settings = step.settings();
        settings
            .accounts
            .iter()
            .filter_map(|(&id, account)| {
                let kept = settings
                    .extensions
                    .get(id.as_str())
                    .filter(|_| settings.has_on(id.as_str()))?;
                if !ours_in(&kept.manifest).is_ok_and(|ours| ours.scopes.database) {
                    return None;
                }
                if !settings.is_signed_in(id) || settings.has_expired(id) {
                    return None;
                }
                let installation = settings.installation(id.as_str()).unwrap_or_default();
                Some((id, installation, account.since_ms, kept.mark.clone()))
            })
            .collect()
    };
    let mut live = BTreeMap::new();
    for (id, installation, since_ms, mark) in accounts {
        let Some((user_id, who, scopes)) =
            sign_ins::identity_in_step(step, ToolOwner::Extension(id))
        else {
            continue;
        };
        let generation = generation_hash(since_ms, user_id.as_deref(), who.as_deref(), &scopes);
        live.insert(DbKey::account(id, installation, generation), mark);
    }
    live
}

pub fn validate_package_migrations(package: &Package) -> std::result::Result<(), String> {
    validate_migrations(&package.migrations)
}

pub fn validate_migrations(migrations: &[Migration]) -> std::result::Result<(), String> {
    if migrations.is_empty() {
        return Ok(());
    }
    let steps = migration_steps(migrations);
    ExtensionDb::validate_migrations(&steps).map_err(|err| err.to_string())
}

fn migration_steps(migrations: &[Migration]) -> Vec<MigrationStep<'_>> {
    migrations
        .iter()
        .map(|its| MigrationStep {
            name: &its.name,
            sql: &its.sql,
        })
        .collect()
}

struct Slot {
    db: ExtensionDb,
    revision_mark: String,
    revision_seq: u64,
}

enum SlotCell {
    Unopened { path: PathBuf },
    Open(Slot),
    Retired,
}

struct PoolEntry {
    cell: Arc<Mutex<SlotCell>>,
    last_used: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveEntry {
    revision_mark: String,
    revision_seq: u64,
}

struct PoolState {
    clock: u64,
    revision_counter: u64,
    live_generation: u64,
    closed: bool,
    pruned_once: bool,
    deferred_disk_prune: bool,
    live: Option<BTreeMap<DbKey, ActiveEntry>>,
    entries: BTreeMap<DbKey, PoolEntry>,
    retired: Vec<(PathBuf, Arc<Mutex<SlotCell>>)>,
    pending_unlink: Vec<PathBuf>,
    unlinking: BTreeSet<String>,
    needs_disk_prune: bool,
}

impl PoolState {
    fn keep_filenames(&self) -> BTreeSet<String> {
        let mut keep = BTreeSet::new();
        if let Some(live) = &self.live {
            for key in live.keys() {
                keep.insert(key.filename());
            }
        }
        for key in self.entries.keys() {
            keep.insert(key.filename());
        }
        for (path, _) in &self.retired {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                keep.insert(name.to_owned());
            }
        }
        keep
    }
}

#[derive(Clone)]
pub struct DbPool {
    home: PathBuf,
    inner: Arc<Mutex<PoolState>>,
    unlink_done: Arc<Condvar>,
    prune_lock: Arc<Mutex<()>>,
}

impl std::fmt::Debug for DbPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbPool").field("home", &self.home).finish()
    }
}

impl PartialEq for DbPool {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl DbPool {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            inner: Arc::new(Mutex::new(PoolState {
                clock: 0,
                revision_counter: 0,
                live_generation: 0,
                closed: false,
                pruned_once: false,
                deferred_disk_prune: false,
                live: None,
                entries: BTreeMap::new(),
                retired: Vec::new(),
                pending_unlink: Vec::new(),
                unlinking: BTreeSet::new(),
                needs_disk_prune: false,
            })),
            unlink_done: Arc::new(Condvar::new()),
            prune_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn sync_live(&self, next: BTreeMap<DbKey, String>, allow_disk_prune: bool) -> bool {
        let mut state = self.inner.lock().unwrap();
        if state.closed {
            return false;
        }
        let was_uninitialized = state.live.is_none();
        let mut next_live = BTreeMap::new();
        let mut changed_any = was_uninitialized;
        for (key, mark) in next {
            let seq = match state.live.as_ref().and_then(|old| old.get(&key)) {
                Some(prev) if prev.revision_mark == mark => prev.revision_seq,
                _ => {
                    changed_any = true;
                    state.revision_counter += 1;
                    state.revision_counter
                }
            };
            next_live.insert(
                key,
                ActiveEntry {
                    revision_mark: mark,
                    revision_seq: seq,
                },
            );
        }
        let removed_any = state
            .live
            .as_ref()
            .is_some_and(|old| old.keys().any(|key| !next_live.contains_key(key)));
        let needs_deferred_prune =
            allow_disk_prune && (state.deferred_disk_prune || !state.pruned_once);
        if !changed_any && !removed_any && !needs_deferred_prune {
            return false;
        }
        if changed_any || removed_any {
            state.live = Some(next_live);
            state.live_generation += 1;
        }

        let stale: Vec<DbKey> = state
            .entries
            .keys()
            .filter(|key| {
                state
                    .live
                    .as_ref()
                    .is_some_and(|live| !live.contains_key(*key))
            })
            .cloned()
            .collect();
        for key in stale {
            let Some(entry) = state.entries.remove(&key) else {
                continue;
            };
            if allow_disk_prune {
                let path = key.path_in(&self.home);
                if Arc::strong_count(&entry.cell) == 1 {
                    *entry.cell.lock().unwrap() = SlotCell::Retired;
                    state.pending_unlink.push(path);
                } else {
                    state.retired.push((path, entry.cell));
                }
            } else if Arc::strong_count(&entry.cell) == 1 {
                *entry.cell.lock().unwrap() = SlotCell::Retired;
            }
        }

        if allow_disk_prune {
            if needs_deferred_prune || removed_any || !state.pending_unlink.is_empty() {
                state.pruned_once = true;
                state.deferred_disk_prune = false;
                state.needs_disk_prune = true;
                true
            } else {
                false
            }
        } else {
            if was_uninitialized || removed_any {
                state.deferred_disk_prune = true;
            }
            false
        }
    }

    pub fn take_pending_prune(&self) -> Option<Self> {
        let mut state = self.inner.lock().unwrap();
        if state.needs_disk_prune && !state.closed {
            state.needs_disk_prune = false;
            Some(self.clone())
        } else {
            None
        }
    }

    pub fn prune_orphans_on_disk(&self) {
        let _prune = self.prune_lock.lock().unwrap();
        loop {
            let (generation, to_unlink, keep_files) = {
                let mut state = self.inner.lock().unwrap();
                if state.closed {
                    return;
                }
                let mut to_unlink = std::mem::take(&mut state.pending_unlink);
                drain_retired_locked(&mut state.retired, &mut to_unlink);
                let keep_files = state.keep_filenames();
                to_unlink.retain(|path| {
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .is_none_or(|name| !keep_files.contains(name))
                });
                for path in &to_unlink {
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        state.unlinking.insert(name.to_owned());
                    }
                }
                (state.live_generation, to_unlink, keep_files)
            };
            self.unlink_paths(&to_unlink);

            let dir = folder(&self.home);
            let mut candidates = Vec::new();
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_file() {
                        continue;
                    }
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if name.ends_with(".db") && !keep_files.contains(name) {
                        candidates.push(path);
                    }
                }
            }
            if candidates.is_empty() {
                return;
            }
            let confirmed = {
                let mut state = self.inner.lock().unwrap();
                if state.closed {
                    return;
                }
                if state.live_generation != generation {
                    continue;
                }
                let live_now = state.keep_filenames();
                candidates.retain(|path| {
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .is_none_or(|name| !live_now.contains(name))
                });
                for path in &candidates {
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        state.unlinking.insert(name.to_owned());
                    }
                }
                candidates
            };
            self.unlink_paths(&confirmed);
            return;
        }
    }

    pub fn close_all(&self) {
        let cells = {
            let mut state = self.inner.lock().unwrap();
            state.closed = true;
            state.live = Some(BTreeMap::new());
            state.needs_disk_prune = false;
            state.pending_unlink.clear();
            let mut cells: Vec<Arc<Mutex<SlotCell>>> = state
                .entries
                .drain_filter_all()
                .into_iter()
                .map(|(_, entry)| entry.cell)
                .collect();
            for (_, cell) in state.retired.drain(..) {
                cells.push(cell);
            }
            cells
        };
        for cell in cells {
            *cell.lock().unwrap() = SlotCell::Retired;
        }
        let _prune = self.prune_lock.lock().unwrap();
    }

    pub fn run_account(
        &self,
        key: &DbKey,
        revision_mark: &str,
        migrations: &[Migration],
        ask: &DbAsk,
        budget: &mut RenderBudget,
        cancel: Option<&Arc<Cancellation>>,
    ) -> std::result::Result<Value, PoolError> {
        let mut checkout = self.checkout_account(key, revision_mark)?;
        let result = loop {
            if cancel.is_some_and(|c| c.is_cancelled()) {
                break Err(PoolError::Db(DbError::Cancelled));
            }
            let (cell, expected_seq) = &checkout;
            let mut guard = cell.lock().unwrap();
            if let Err(err) = self.verify_live(key, revision_mark, *expected_seq) {
                break Err(err);
            }
            match &mut *guard {
                SlotCell::Retired => {
                    drop(guard);
                    checkout = match self.checkout_account(key, revision_mark) {
                        Ok(next) => next,
                        Err(err) => break Err(err),
                    };
                    continue;
                }
                SlotCell::Unopened { path } => {
                    let steps = migration_steps(migrations);
                    let db = match ExtensionDb::open_file_cancellable(path, &steps, cancel) {
                        Ok(db) => db,
                        Err(err) => break Err(PoolError::Db(err)),
                    };
                    *guard = SlotCell::Open(Slot {
                        db,
                        revision_mark: revision_mark.to_owned(),
                        revision_seq: *expected_seq,
                    });
                }
                SlotCell::Open(slot) => {
                    if *expected_seq > 0 && slot.revision_seq > *expected_seq {
                        break Err(PoolError::Stale);
                    }
                    if slot.revision_mark != revision_mark {
                        let steps = migration_steps(migrations);
                        if let Err(err) = slot.db.migrate(&steps, true, cancel) {
                            *guard = SlotCell::Unopened {
                                path: key.path_in(&self.home),
                            };
                            break Err(PoolError::Db(err));
                        }
                        slot.revision_mark = revision_mark.to_owned();
                        slot.revision_seq = *expected_seq;
                    }
                }
            }
            let SlotCell::Open(slot) = &mut *guard else {
                unreachable!()
            };
            break execute_ask(&mut slot.db, ask, budget, cancel).map_err(PoolError::Db);
        };
        drop(checkout);
        self.drain_retired();
        result
    }

    fn checkout_account(
        &self,
        key: &DbKey,
        revision_mark: &str,
    ) -> std::result::Result<(Arc<Mutex<SlotCell>>, u64), PoolError> {
        let filename = key.filename();
        let mut state = self.inner.lock().unwrap();
        while state.unlinking.contains(&filename) {
            state = self.unlink_done.wait(state).unwrap();
        }
        if state.closed {
            return Err(PoolError::Revoked);
        }
        let expected_seq = match &state.live {
            Some(live) => {
                let Some(active) = live.get(key) else {
                    return Err(PoolError::Revoked);
                };
                if active.revision_mark != revision_mark {
                    return Err(PoolError::Stale);
                }
                active.revision_seq
            }
            None => 0,
        };
        state.clock += 1;
        let now = state.clock;
        if let Some(entry) = state.entries.get_mut(key) {
            entry.last_used = now;
            return Ok((Arc::clone(&entry.cell), expected_seq));
        }
        evict_lru(&mut state.entries, MAX_OPEN_DBS);
        let path = key.path_in(&self.home);
        let cell = Arc::new(Mutex::new(SlotCell::Unopened { path }));
        state.entries.insert(
            key.clone(),
            PoolEntry {
                cell: Arc::clone(&cell),
                last_used: now,
            },
        );
        Ok((cell, expected_seq))
    }

    fn verify_live(
        &self,
        key: &DbKey,
        revision_mark: &str,
        expected_seq: u64,
    ) -> std::result::Result<(), PoolError> {
        let state = self.inner.lock().unwrap();
        if state.closed {
            return Err(PoolError::Revoked);
        }
        if let Some(live) = &state.live {
            let Some(active) = live.get(key) else {
                return Err(PoolError::Revoked);
            };
            if active.revision_mark != revision_mark || active.revision_seq != expected_seq {
                return Err(PoolError::Stale);
            }
        }
        Ok(())
    }

    fn drain_retired(&self) {
        let to_unlink = {
            let mut state = self.inner.lock().unwrap();
            if state.closed {
                return;
            }
            let mut to_unlink = Vec::new();
            drain_retired_locked(&mut state.retired, &mut to_unlink);
            let keep_files = state.keep_filenames();
            to_unlink.retain(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_none_or(|name| !keep_files.contains(name))
            });
            for path in &to_unlink {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    state.unlinking.insert(name.to_owned());
                }
            }
            to_unlink
        };
        self.unlink_paths(&to_unlink);
    }

    fn unlink_paths(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        for path in paths {
            let _ = remove_db_files(path);
        }
        let mut state = self.inner.lock().unwrap();
        for path in paths {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                state.unlinking.remove(name);
            }
        }
        self.unlink_done.notify_all();
    }
}

trait DrainAll<K, V> {
    fn drain_filter_all(&mut self) -> Vec<(K, V)>;
}

impl<K: Ord, V> DrainAll<K, V> for BTreeMap<K, V> {
    fn drain_filter_all(&mut self) -> Vec<(K, V)> {
        std::mem::take(self).into_iter().collect()
    }
}

fn drain_retired_locked(
    retired: &mut Vec<(PathBuf, Arc<Mutex<SlotCell>>)>,
    to_unlink: &mut Vec<PathBuf>,
) {
    let mut keep = Vec::with_capacity(retired.len());
    for (path, cell) in retired.drain(..) {
        if Arc::strong_count(&cell) == 1 {
            *cell.lock().unwrap() = SlotCell::Retired;
            to_unlink.push(path);
        } else {
            keep.push((path, cell));
        }
    }
    *retired = keep;
}

fn evict_lru<K: Ord + Clone>(entries: &mut BTreeMap<K, PoolEntry>, max: usize) {
    while entries.len() >= max {
        let victim = entries
            .iter()
            .filter(|(_, entry)| Arc::strong_count(&entry.cell) == 1)
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| key.clone());
        let Some(victim) = victim else {
            break;
        };
        if let Some(entry) = entries.remove(&victim) {
            *entry.cell.lock().unwrap() = SlotCell::Retired;
        }
    }
}

fn execute_ask(
    db: &mut ExtensionDb,
    ask: &DbAsk,
    budget: &mut RenderBudget,
    cancel: Option<&Arc<Cancellation>>,
) -> std::result::Result<Value, DbError> {
    match ask {
        DbAsk::DbQuery { sql, params } => db
            .query(sql, params, budget, cancel)
            .map(|rows| json!(rows)),
        DbAsk::DbExec { sql, params } => db
            .exec(sql, params, budget, cancel)
            .map(|write| json!(write)),
        DbAsk::DbBatch { statements } => db
            .batch(statements, budget, cancel)
            .map(|results| json!(results)),
    }
}
