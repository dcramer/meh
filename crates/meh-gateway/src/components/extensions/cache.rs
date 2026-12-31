use crate::{
    Result, Step, View,
    base::GatewayStorage,
    now_ms,
    shared::{
        account::{changed_meanwhile, refused},
        sign_ins,
    },
};
use meh_daemon_common::{blocking_mutex::block_in_place, private};
use meh_extensions::{
    CacheAsk, CacheBudget,
    cache::{
        ACCESS_TOUCH_INTERVAL_MS, MAX_BYTES_PER_NAMESPACE, MAX_ENTRIES_PER_NAMESPACE,
        MAX_TOTAL_BYTES, prefix_upper_bound, serialize_value, validate_key, validate_prefix,
        validate_ttl,
    },
};
use meh_link::shared::{State, ToolOwner};
use meh_proto::extension::{ExtensionId, ours_in};
use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeSet,
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const SCHEMA_VERSION: i64 = 1;
const BUSY_TIMEOUT: Duration = Duration::from_millis(500);
const SCHEMA: &str = "
CREATE TABLE entries (
    namespace TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    updated_ms INTEGER NOT NULL,
    expires_ms INTEGER,
    accessed_ms INTEGER NOT NULL,
    access_seq INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    PRIMARY KEY (namespace, key)
) STRICT, WITHOUT ROWID;
CREATE INDEX entries_by_ns_access ON entries (namespace, access_seq, key);
CREATE INDEX entries_by_global_access ON entries (access_seq);
CREATE INDEX entries_by_expiry ON entries (expires_ms) WHERE expires_ms IS NOT NULL;
";

pub fn delete_all(home: &Path) {
    GatewayStorage::new(home).delete_extension_cache();
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountCacheAccess {
    pub extension: ExtensionId,
    pub installation: String,
    pub generation: String,
    pub package_mark: String,
}

impl AccountCacheAccess {
    pub fn namespace(&self) -> String {
        namespace_for(self.extension, &self.installation, &self.generation)
    }
}

pub fn namespace_for(extension: ExtensionId, installation: &str, generation: &str) -> String {
    sha256_hex(&format!(
        "{extension}\0{installation}\0account:{generation}"
    ))
}

fn own_namespace(extension: &str, installation: &str) -> String {
    sha256_hex(&format!("{extension}\0{installation}\0extension"))
}

fn own_namespaces(state: &State) -> impl Iterator<Item = String> {
    let on = state.extensions.keys().filter(|id| state.has_on(id));
    on.map(|id| own_namespace(id, &state.installation(id).unwrap_or_default()))
}

pub struct OwnCache {
    cache: ExtensionCache,
    namespace: String,
    budget: Arc<Mutex<CacheBudget>>,
}

impl OwnCache {
    pub fn of(view: &View, extension: &str) -> Self {
        let installation = view.index().state.installation(extension);
        Self {
            cache: super::cache(view),
            namespace: own_namespace(extension, &installation.unwrap_or_default()),
            budget: Arc::default(),
        }
    }

    pub async fn run(&self, ask: CacheAsk) -> std::result::Result<Value, String> {
        let (cache, namespace) = (self.cache.clone(), self.namespace.clone());
        let budget = Arc::clone(&self.budget);
        meh_telemetry::blocking(move || cache.run(&namespace, &ask, &mut budget.lock().unwrap()))
            .await
            .map_err(|error| error.to_string())?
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

pub fn account_cache_access(view: &View, id: ExtensionId) -> Result<AccountCacheAccess> {
    view.still_works()?;
    let state = &view.index().state;
    let kept = state
        .extensions
        .get(id.as_str())
        .filter(|_| state.has_on(id.as_str()))
        .ok_or_else(|| refused("it was removed"))?;
    let ours = ours_in(&kept.manifest).map_err(refused)?;
    if !ours.has_any_account_page() {
        return Err(refused("it has no page of an account"));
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
    Ok(AccountCacheAccess {
        extension: id,
        installation,
        generation,
        package_mark: kept.mark.clone(),
    })
}

pub fn validate_account_cache_access(view: &View, expected: &AccountCacheAccess) -> Result<()> {
    let now = account_cache_access(view, expected.extension)?;
    if now != *expected {
        return Err(changed_meanwhile());
    }
    Ok(())
}

pub fn live_namespaces_from_view(view: &View) -> BTreeSet<String> {
    let state = &view.index().state;
    let mut live = BTreeSet::new();
    for id in state.accounts.keys().copied() {
        if let Ok(access) = account_cache_access(view, id) {
            live.insert(access.namespace());
        }
    }
    live.extend(own_namespaces(state));
    live
}

pub fn live_namespaces_from_step(step: &mut Step) -> BTreeSet<String> {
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
                if !ours_in(&kept.manifest).is_ok_and(|ours| ours.has_any_account_page()) {
                    return None;
                }
                if !settings.is_signed_in(id) || settings.has_expired(id) {
                    return None;
                }
                let installation = settings.installation(id.as_str()).unwrap_or_default();
                Some((id, installation, account.since_ms))
            })
            .collect()
    };
    let mut live = BTreeSet::new();
    for (id, installation, since_ms) in accounts {
        let Some((user_id, who, scopes)) =
            sign_ins::identity_in_step(step, ToolOwner::Extension(id))
        else {
            continue;
        };
        let generation = generation_hash(since_ms, user_id.as_deref(), who.as_deref(), &scopes);
        live.insert(namespace_for(id, &installation, &generation));
    }
    live.extend(own_namespaces(step.settings()));
    live
}

struct Inner {
    path: PathBuf,
    conn: Option<Connection>,
    next_seq: i64,
    live: BTreeSet<String>,
    has_pruned: bool,
    pending_prune: bool,
    closed: bool,
}

#[derive(Clone)]
pub struct ExtensionCache {
    inner: Arc<Mutex<Inner>>,
    pending_prune: Arc<AtomicBool>,
}

impl std::fmt::Debug for ExtensionCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtensionCache").finish_non_exhaustive()
    }
}

impl PartialEq for ExtensionCache {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

fn remove_cache_files(path: &Path) {
    private::remove_or_report(path);
    for sidecar in private::beside(path) {
        private::remove_or_report(&sidecar);
    }
}

fn open_and_init(path: &Path) -> std::result::Result<(Connection, i64), rusqlite::Error> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(error) = private::keep_to_you(path) {
        return Err(rusqlite::Error::ToSqlConversionFailure(error.into()));
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "secure_delete", true)?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == 0 {
        let has_tables: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table')",
            [],
            |row| row.get(0),
        )?;
        if has_tables {
            return Err(rusqlite::Error::InvalidQuery);
        }
        conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        if let Err(error) = private::keep_to_you(path) {
            return Err(rusqlite::Error::ToSqlConversionFailure(error.into()));
        }
        return Ok((conn, 0));
    }
    if version != SCHEMA_VERSION {
        return Err(rusqlite::Error::InvalidQuery);
    }
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    let max_seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(access_seq), 0) FROM entries",
        [],
        |r| r.get(0),
    )?;
    if let Err(error) = private::keep_to_you(path) {
        return Err(rusqlite::Error::ToSqlConversionFailure(error.into()));
    }
    Ok((conn, max_seq))
}

fn open_self_healing(path: &Path) -> std::result::Result<(Connection, i64), String> {
    match open_and_init(path) {
        Ok(ok) => Ok(ok),
        Err(first) => {
            tracing::warn!(error = %first, "recreating extension cache database");
            remove_cache_files(path);
            open_and_init(path).map_err(|err| format!("cache error: {err}"))
        }
    }
}

impl Inner {
    fn ensure_open(&mut self) -> std::result::Result<(), String> {
        if self.closed {
            return Err("cache is closed".to_owned());
        }
        if self.conn.is_none() {
            let (conn, max_seq) = open_self_healing(&self.path)?;
            self.conn = Some(conn);
            self.next_seq = max_seq;
        }
        Ok(())
    }

    fn next_seq(&mut self) -> i64 {
        self.next_seq = self.next_seq.saturating_add(1);
        self.next_seq
    }
}

impl ExtensionCache {
    pub fn at(path: PathBuf) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                path,
                conn: None,
                next_seq: 0,
                live: BTreeSet::new(),
                has_pruned: false,
                pending_prune: false,
                closed: false,
            })),
            pending_prune: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn sync_live(&self, live: BTreeSet<String>, allow_prune: bool) {
        let mut inner = self.inner.lock().unwrap();
        let changed = inner.live != live;
        inner.live = live;
        if !allow_prune {
            inner.pending_prune = false;
            self.pending_prune.store(false, Ordering::Release);
        } else if changed || !inner.has_pruned {
            inner.pending_prune = true;
            if !inner.closed {
                self.pending_prune.store(true, Ordering::Release);
            }
        }
    }

    pub fn take_pending_prune(&self) -> Option<Self> {
        self.pending_prune
            .swap(false, Ordering::AcqRel)
            .then(|| self.clone())
    }

    pub fn close(&self) {
        self.pending_prune.store(false, Ordering::Release);
        let mut inner = self.inner.lock().unwrap();
        inner.closed = true;
        inner.pending_prune = false;
        inner.conn.take();
    }

    pub fn prune_orphans(&self) {
        block_in_place(|| {
            let mut inner = self.inner.lock().unwrap();
            if inner.closed || !inner.pending_prune {
                return;
            }
            inner.pending_prune = false;
            inner.has_pruned = true;
            if inner.conn.is_none() && !inner.path.exists() {
                return;
            }
            if inner.ensure_open().is_err() {
                return;
            }
            let live = inner.live.clone();
            let now = i64::try_from(now_ms()).unwrap_or(i64::MAX);
            let Some(conn) = inner.conn.as_mut() else {
                return;
            };
            let pruned = prune_connection(conn, &live, now);
            if let Err(error) = pruned {
                tracing::warn!(error = %error, "recreating extension cache after prune error");
                inner.conn.take();
                remove_cache_files(&inner.path);
            }
        });
    }

    pub fn run(
        &self,
        namespace: &str,
        ask: &CacheAsk,
        budget: &mut CacheBudget,
    ) -> std::result::Result<Value, String> {
        self.run_at(namespace, ask, budget, now_ms())
    }

    pub fn run_at(
        &self,
        namespace: &str,
        ask: &CacheAsk,
        budget: &mut CacheBudget,
        now_ms: u64,
    ) -> std::result::Result<Value, String> {
        budget.charge_op()?;
        let mut inner = self.inner.lock().unwrap();
        if inner.closed {
            return Err("cache is closed".to_owned());
        }
        if !inner.live.contains(namespace) {
            return Err("this cache was removed".to_owned());
        }
        let now = i64::try_from(now_ms).unwrap_or(i64::MAX);
        match ask {
            CacheAsk::CacheGet { key } => {
                validate_key(key)?;
                if inner.conn.is_none() && !inner.path.exists() {
                    return Ok(json!({ "hit": false }));
                }
                inner.ensure_open()?;
                let row: Option<(String, Option<i64>, i64, i64)> = {
                    let conn = inner.conn.as_ref().unwrap();
                    match conn
                        .query_row(
                            "SELECT value, expires_ms, accessed_ms, bytes FROM entries WHERE namespace = ?1 AND key = ?2",
                            params![namespace, key],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                        )
                        .optional()
                    {
                        Ok(row) => row,
                        Err(err) if is_corrupt_sqlite_error(&err) => {
                            inner.heal_corrupt("cache get", &err);
                            return Ok(json!({ "hit": false }));
                        }
                        Err(err) => return Err(format!("cache error: {err}")),
                    }
                };
                let Some((raw, expires_ms, accessed_ms, bytes)) = row else {
                    return Ok(json!({ "hit": false }));
                };
                if expires_ms.is_some_and(|exp| exp <= now) {
                    let conn = inner.conn.as_ref().unwrap();
                    if let Err(err) = conn.execute(
                        "DELETE FROM entries WHERE namespace = ?1 AND key = ?2",
                        params![namespace, key],
                    ) && is_corrupt_sqlite_error(&err)
                    {
                        inner.heal_corrupt("cache get expire", &err);
                    }
                    return Ok(json!({ "hit": false }));
                }
                let bytes = usize::try_from(bytes.max(0)).unwrap_or(usize::MAX);
                budget.charge_read(bytes)?;
                if now.saturating_sub(accessed_ms)
                    >= i64::try_from(ACCESS_TOUCH_INTERVAL_MS).unwrap_or(i64::MAX)
                {
                    let seq = inner.next_seq();
                    let conn = inner.conn.as_ref().unwrap();
                    if let Err(err) = conn.execute(
                        "UPDATE entries SET accessed_ms = ?3, access_seq = ?4 WHERE namespace = ?1 AND key = ?2",
                        params![namespace, key, now, seq],
                    ) && is_corrupt_sqlite_error(&err)
                    {
                        inner.heal_corrupt("cache get touch", &err);
                    }
                }
                let value: Value = match serde_json::from_str(&raw) {
                    Ok(v) => v,
                    Err(_) => {
                        let conn = inner.conn.as_ref().unwrap();
                        let _ = conn.execute(
                            "DELETE FROM entries WHERE namespace = ?1 AND key = ?2",
                            params![namespace, key],
                        );
                        return Ok(json!({ "hit": false }));
                    }
                };
                Ok(json!({ "hit": true, "value": value }))
            }
            CacheAsk::CacheSet { key, value, ttl_ms }
            | CacheAsk::CacheAdd { key, value, ttl_ms } => {
                validate_key(key)?;
                let entry = NewEntry {
                    key,
                    serialized: &serialize_value(value)?,
                    ttl_ms: validate_ttl(*ttl_ms)?,
                    only_if_absent: matches!(ask, CacheAsk::CacheAdd { .. }),
                };
                budget.charge_write(entry.bytes())?;
                inner.ensure_open()?;
                let wrote = match write_entry(&mut inner, namespace, &entry, now) {
                    Err(err) if is_corrupt_sqlite_error(&err) => {
                        inner.heal_corrupt("cache set", &err);
                        inner.ensure_open()?;
                        write_entry(&mut inner, namespace, &entry, now)
                    }
                    wrote => wrote,
                };
                let added = wrote.map_err(|err| format!("cache error: {err}"))?;
                Ok(match entry.only_if_absent {
                    true => json!({ "added": added }),
                    false => Value::Null,
                })
            }
            CacheAsk::CacheDelete { key } => {
                validate_key(key)?;
                if inner.conn.is_none() && !inner.path.exists() {
                    return Ok(Value::Null);
                }
                inner.ensure_open()?;
                let conn = inner.conn.as_ref().unwrap();
                match conn.execute(
                    "DELETE FROM entries WHERE namespace = ?1 AND key = ?2",
                    params![namespace, key],
                ) {
                    Ok(_) => Ok(Value::Null),
                    Err(err) if is_corrupt_sqlite_error(&err) => {
                        inner.heal_corrupt("cache delete", &err);
                        Ok(Value::Null)
                    }
                    Err(err) => Err(format!("cache error: {err}")),
                }
            }
            CacheAsk::CacheClear { prefix } => {
                if let Some(prefix) = prefix.as_deref() {
                    validate_prefix(prefix)?;
                }
                if inner.conn.is_none() && !inner.path.exists() {
                    return Ok(Value::Null);
                }
                inner.ensure_open()?;
                let res = {
                    let conn = inner.conn.as_ref().unwrap();
                    match prefix.as_deref() {
                        None | Some("") => conn.execute(
                            "DELETE FROM entries WHERE namespace = ?1",
                            params![namespace],
                        ),
                        Some(prefix) => match prefix_upper_bound(prefix) {
                            Some(upper) => conn.execute(
                                "DELETE FROM entries WHERE namespace = ?1 AND key >= ?2 AND key < ?3",
                                params![namespace, prefix, upper],
                            ),
                            None => conn.execute(
                                "DELETE FROM entries WHERE namespace = ?1 AND key >= ?2",
                                params![namespace, prefix],
                            ),
                        },
                    }
                };
                match res {
                    Ok(_) => {
                        if let Some(conn) = inner.conn.as_ref() {
                            let _ = conn.execute_batch("PRAGMA incremental_vacuum(64);");
                        }
                        Ok(Value::Null)
                    }
                    Err(err) if is_corrupt_sqlite_error(&err) => {
                        inner.heal_corrupt("cache clear", &err);
                        Ok(Value::Null)
                    }
                    Err(err) => Err(format!("cache error: {err}")),
                }
            }
        }
    }
}

impl Inner {
    fn heal_corrupt(&mut self, op: &str, err: &rusqlite::Error) {
        tracing::warn!(op, error = %err, "recreating corrupt extension cache");
        self.conn.take();
        remove_cache_files(&self.path);
    }
}

fn is_corrupt_sqlite_error(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase,
                ..
            },
            _
        )
    )
}

struct NewEntry<'a> {
    key: &'a str,
    serialized: &'a str,
    ttl_ms: Option<u64>,
    only_if_absent: bool,
}

impl NewEntry<'_> {
    fn bytes(&self) -> usize {
        self.key.len() + self.serialized.len()
    }
}

fn write_entry(
    inner: &mut Inner,
    namespace: &str,
    entry: &NewEntry<'_>,
    now: i64,
) -> rusqlite::Result<bool> {
    let seq = inner.next_seq();
    let NewEntry {
        key,
        serialized,
        ttl_ms,
        only_if_absent,
    } = *entry;
    let expires_ms = ttl_ms.map(|ttl| now.saturating_add(i64::try_from(ttl).unwrap_or(i64::MAX)));
    let bytes = i64::try_from(entry.bytes()).unwrap_or(i64::MAX);
    let conn = inner.conn.as_mut().unwrap();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM entries WHERE expires_ms IS NOT NULL AND expires_ms <= ?1",
        params![now],
    )?;
    let wrote = tx.execute(
        "INSERT INTO entries (namespace, key, value, updated_ms, expires_ms, accessed_ms, access_seq, bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?4, ?6, ?7)
         ON CONFLICT (namespace, key) DO UPDATE SET
             value = excluded.value,
             updated_ms = excluded.updated_ms,
             expires_ms = excluded.expires_ms,
             accessed_ms = excluded.accessed_ms,
             access_seq = excluded.access_seq,
             bytes = excluded.bytes
         WHERE NOT ?8",
        params![namespace, key, serialized, now, expires_ms, seq, bytes, only_if_absent],
    )?;
    evict_namespace(&tx, namespace, key)?;
    evict_global(&tx, namespace, key)?;
    tx.commit()?;
    Ok(wrote > 0)
}

fn evict_namespace(
    tx: &rusqlite::Transaction<'_>,
    namespace: &str,
    keep_key: &str,
) -> rusqlite::Result<()> {
    let max_entries = i64::try_from(MAX_ENTRIES_PER_NAMESPACE).unwrap_or(i64::MAX);
    let max_bytes = i64::try_from(MAX_BYTES_PER_NAMESPACE).unwrap_or(i64::MAX);
    let (mut count, mut total_bytes): (i64, i64) = tx.query_row(
        "SELECT COUNT(*), COALESCE(SUM(bytes), 0) FROM entries WHERE namespace = ?1",
        params![namespace],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    while count > max_entries || total_bytes > max_bytes {
        let batch = (count - max_entries).clamp(16, 64);
        let victims: Vec<(String, i64)> = {
            let mut stmt = tx.prepare_cached(
                "SELECT key, bytes FROM entries
                 WHERE namespace = ?1 AND key != ?2
                 ORDER BY access_seq ASC, key ASC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![namespace, keep_key, batch], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if victims.is_empty() {
            return Ok(());
        }
        let mut del = tx.prepare_cached("DELETE FROM entries WHERE namespace = ?1 AND key = ?2")?;
        for (key, bytes) in victims {
            del.execute(params![namespace, key])?;
            count -= 1;
            total_bytes -= bytes;
            if count <= max_entries && total_bytes <= max_bytes {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn evict_global(
    tx: &rusqlite::Transaction<'_>,
    keep_namespace: &str,
    keep_key: &str,
) -> rusqlite::Result<()> {
    let max_total = i64::try_from(MAX_TOTAL_BYTES).unwrap_or(i64::MAX);
    let mut total_bytes: i64 =
        tx.query_row("SELECT COALESCE(SUM(bytes), 0) FROM entries", [], |r| {
            r.get(0)
        })?;
    while total_bytes > max_total {
        let victims: Vec<(String, String, i64)> = {
            let mut stmt = tx.prepare_cached(
                "SELECT namespace, key, bytes FROM entries
                 WHERE NOT (namespace = ?1 AND key = ?2)
                 ORDER BY access_seq ASC
                 LIMIT 64",
            )?;
            let rows = stmt.query_map(params![keep_namespace, keep_key], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if victims.is_empty() {
            return Ok(());
        }
        let mut del = tx.prepare_cached("DELETE FROM entries WHERE namespace = ?1 AND key = ?2")?;
        for (ns, key, bytes) in victims {
            del.execute(params![ns, key])?;
            total_bytes -= bytes;
            if total_bytes <= max_total {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn prune_connection(
    conn: &mut Connection,
    live: &BTreeSet<String>,
    now: i64,
) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM entries WHERE expires_ms IS NOT NULL AND expires_ms <= ?1",
        params![now],
    )?;
    let stored: Vec<String> = {
        let mut stmt = tx.prepare("SELECT DISTINCT namespace FROM entries")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut del = tx.prepare("DELETE FROM entries WHERE namespace = ?1")?;
    let mut removed = false;
    for ns in stored {
        if !live.contains(&ns) {
            del.execute(params![ns])?;
            removed = true;
        }
    }
    drop(del);
    tx.commit()?;
    if removed {
        let _ = conn.execute_batch("PRAGMA incremental_vacuum(256);");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::TestDir;

    #[test]
    fn sqlite_cache_persists_isolates_expires_evicts_and_prunes() {
        let dir = TestDir::new();
        let path = dir.join("extension-cache.db");
        let cache = ExtensionCache::at(path.clone());
        let ns_a = "ns-a";
        let ns_b = "ns-b";
        cache.sync_live([ns_a.to_owned(), ns_b.to_owned()].into(), true);

        let mut b = CacheBudget::default();
        assert_eq!(
            cache
                .run_at(ns_a, &CacheAsk::CacheGet { key: "k".into() }, &mut b, 1000)
                .unwrap(),
            json!({ "hit": false })
        );
        cache
            .run_at(
                ns_a,
                &CacheAsk::CacheSet {
                    key: "k".into(),
                    value: Value::Null,
                    ttl_ms: Some(100),
                },
                &mut b,
                1000,
            )
            .unwrap();
        assert_eq!(
            cache
                .run_at(ns_a, &CacheAsk::CacheGet { key: "k".into() }, &mut b, 1050)
                .unwrap(),
            json!({ "hit": true, "value": null })
        );
        assert_eq!(
            cache
                .run_at(ns_a, &CacheAsk::CacheGet { key: "k".into() }, &mut b, 1100)
                .unwrap(),
            json!({ "hit": false })
        );

        for key in ["ov|1", "ov|2", "ov%3", "ov_4", "dt|1"] {
            cache
                .run_at(
                    ns_a,
                    &CacheAsk::CacheSet {
                        key: key.into(),
                        value: json!(key),
                        ttl_ms: None,
                    },
                    &mut b,
                    2000,
                )
                .unwrap();
        }
        cache
            .run_at(
                ns_b,
                &CacheAsk::CacheSet {
                    key: "ov|1".into(),
                    value: json!("other"),
                    ttl_ms: None,
                },
                &mut b,
                2000,
            )
            .unwrap();
        cache
            .run_at(
                ns_a,
                &CacheAsk::CacheClear {
                    prefix: Some("ov|".into()),
                },
                &mut b,
                2000,
            )
            .unwrap();
        assert_eq!(
            cache
                .run_at(
                    ns_a,
                    &CacheAsk::CacheGet { key: "ov|1".into() },
                    &mut b,
                    2000
                )
                .unwrap(),
            json!({ "hit": false })
        );
        assert_eq!(
            cache
                .run_at(
                    ns_a,
                    &CacheAsk::CacheGet { key: "ov%3".into() },
                    &mut b,
                    2000
                )
                .unwrap(),
            json!({ "hit": true, "value": "ov%3" })
        );
        assert_eq!(
            cache
                .run_at(
                    ns_b,
                    &CacheAsk::CacheGet { key: "ov|1".into() },
                    &mut b,
                    2000
                )
                .unwrap(),
            json!({ "hit": true, "value": "other" })
        );

        cache.close();
        let reopened = ExtensionCache::at(path.clone());
        reopened.sync_live([ns_a.to_owned()].into(), true);
        reopened.prune_orphans();
        let mut b2 = CacheBudget::default();
        assert_eq!(
            reopened
                .run_at(
                    ns_a,
                    &CacheAsk::CacheGet { key: "dt|1".into() },
                    &mut b2,
                    3000
                )
                .unwrap(),
            json!({ "hit": true, "value": "dt|1" })
        );
        assert!(
            reopened
                .run_at(
                    ns_b,
                    &CacheAsk::CacheGet { key: "ov|1".into() },
                    &mut b2,
                    3000
                )
                .is_err()
        );

        reopened.close();
        std::fs::write(&path, b"not a valid sqlite file").unwrap();
        let healed = ExtensionCache::at(path);
        healed.sync_live([ns_a.to_owned()].into(), true);
        let mut b3 = CacheBudget::default();
        assert_eq!(
            healed
                .run_at(
                    ns_a,
                    &CacheAsk::CacheGet { key: "dt|1".into() },
                    &mut b3,
                    4000
                )
                .unwrap(),
            json!({ "hit": false })
        );
        healed
            .run_at(
                ns_a,
                &CacheAsk::CacheSet {
                    key: "after".into(),
                    value: json!(1),
                    ttl_ms: None,
                },
                &mut b3,
                4000,
            )
            .unwrap();
        assert_eq!(
            healed
                .run_at(
                    ns_a,
                    &CacheAsk::CacheGet {
                        key: "after".into()
                    },
                    &mut b3,
                    4000
                )
                .unwrap(),
            json!({ "hit": true, "value": 1 })
        );
    }

    #[test]
    fn sqlite_cache_lru_evicts_oldest_and_keeps_overwritten_entry() {
        let dir = TestDir::new();
        let cache = ExtensionCache::at(dir.join("extension-cache.db"));
        let ns = "ns-lru";
        cache.sync_live([ns.to_owned()].into(), true);
        for i in 0..(MAX_ENTRIES_PER_NAMESPACE + 5) {
            let mut b = CacheBudget::default();
            cache
                .run_at(
                    ns,
                    &CacheAsk::CacheSet {
                        key: format!("k-{i:04}"),
                        value: json!(i),
                        ttl_ms: None,
                    },
                    &mut b,
                    1000,
                )
                .unwrap();
        }
        let mut b = CacheBudget::default();
        assert_eq!(
            cache
                .run_at(
                    ns,
                    &CacheAsk::CacheGet {
                        key: "k-0000".into()
                    },
                    &mut b,
                    1000
                )
                .unwrap(),
            json!({ "hit": false })
        );
        assert_eq!(
            cache
                .run_at(
                    ns,
                    &CacheAsk::CacheGet {
                        key: "k-0004".into()
                    },
                    &mut b,
                    1000
                )
                .unwrap(),
            json!({ "hit": false })
        );
        assert_eq!(
            cache
                .run_at(
                    ns,
                    &CacheAsk::CacheGet {
                        key: "k-0005".into()
                    },
                    &mut b,
                    1000
                )
                .unwrap(),
            json!({ "hit": true, "value": 5 })
        );
        assert_eq!(
            cache
                .run_at(
                    ns,
                    &CacheAsk::CacheGet {
                        key: format!("k-{:04}", MAX_ENTRIES_PER_NAMESPACE + 4)
                    },
                    &mut b,
                    1000,
                )
                .unwrap(),
            json!({ "hit": true, "value": MAX_ENTRIES_PER_NAMESPACE + 4 })
        );
    }

    #[test]
    fn sqlite_cache_heals_runtime_corruption() {
        let corrupt = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            None,
        );
        let notadb = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_NOTADB),
            None,
        );
        let busy = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        );
        assert!(is_corrupt_sqlite_error(&corrupt));
        assert!(is_corrupt_sqlite_error(&notadb));
        assert!(!is_corrupt_sqlite_error(&busy));

        let dir = TestDir::new();
        let path = dir.join("extension-cache.db");
        let cache = ExtensionCache::at(path.clone());
        let ns = "ns-heal";
        cache.sync_live([ns.to_owned()].into(), true);
        let mut b = CacheBudget::default();
        cache
            .run_at(
                ns,
                &CacheAsk::CacheSet {
                    key: "k".into(),
                    value: json!("v"),
                    ttl_ms: None,
                },
                &mut b,
                1000,
            )
            .unwrap();
        {
            let mut inner = cache.inner.lock().unwrap();
            inner.heal_corrupt("test", &corrupt);
            assert!(inner.conn.is_none());
            assert!(!path.exists());
        }
        assert_eq!(
            cache
                .run_at(ns, &CacheAsk::CacheGet { key: "k".into() }, &mut b, 2000)
                .unwrap(),
            json!({ "hit": false })
        );
        cache
            .run_at(
                ns,
                &CacheAsk::CacheSet {
                    key: "k2".into(),
                    value: json!("v2"),
                    ttl_ms: None,
                },
                &mut b,
                2000,
            )
            .unwrap();
        assert_eq!(
            cache
                .run_at(ns, &CacheAsk::CacheGet { key: "k2".into() }, &mut b, 2000)
                .unwrap(),
            json!({ "hit": true, "value": "v2" })
        );
    }
}
