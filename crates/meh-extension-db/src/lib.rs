pub mod cancel;
pub mod migrate;
pub mod policy;
pub mod values;

pub use cancel::Cancellation;
pub use values::{
    MAX_BYTES_PER_QUERY, MAX_BYTES_PER_RENDER, MAX_ROWS_PER_QUERY, MAX_SAFE_INTEGER,
    MAX_STATEMENTS_PER_BATCH, SqlBatchResult, SqlRow, SqlStatement, SqlValue, SqlWrite,
};

use cancel::SlotInterrupt;
use migrate::{RunError, run_in_transaction, user_version, with_foreign_keys_disabled};
use policy::{MIGRATIONS_TABLE, PolicyHandle, PolicyMode, harden_connection};
use rusqlite::{
    Connection, ErrorCode, OpenFlags, Statement, Transaction, TransactionBehavior, types::ValueRef,
};
use serde_json::Map;
use sha2::{Digest as _, Sha256};
use std::{
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use values::{check_column_names, decode_value};

pub const QUERY_TIMEOUT: Duration = Duration::from_millis(500);
pub const EXEC_TIMEOUT: Duration = Duration::from_millis(500);
pub const BATCH_TIMEOUT: Duration = Duration::from_secs(2);
pub const MIGRATE_TIMEOUT: Duration = Duration::from_secs(2);
pub const RENDER_TIME_BUDGET: Duration = Duration::from_secs(5);
pub const RENDER_CALL_BUDGET: u32 = 100;

const BESIDE: [&str; 3] = ["-journal", "-wal", "-shm"];
const PROGRESS_STEPS: i32 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrationStep<'a> {
    pub name: &'a str,
    pub sql: &'a str,
}

#[derive(Clone, Debug)]
pub struct RenderBudget {
    pub calls_used: u32,
    pub max_calls: u32,
    pub time_used: Duration,
    pub max_time: Duration,
    pub bytes_used: usize,
    pub max_bytes: usize,
    pub max_rows_per_query: usize,
    pub max_bytes_per_query: usize,
    pub query_timeout: Duration,
    pub exec_timeout: Duration,
    pub batch_timeout: Duration,
}

impl Default for RenderBudget {
    fn default() -> Self {
        Self {
            calls_used: 0,
            max_calls: RENDER_CALL_BUDGET,
            time_used: Duration::ZERO,
            max_time: RENDER_TIME_BUDGET,
            bytes_used: 0,
            max_bytes: MAX_BYTES_PER_RENDER,
            max_rows_per_query: MAX_ROWS_PER_QUERY,
            max_bytes_per_query: MAX_BYTES_PER_QUERY,
            query_timeout: QUERY_TIMEOUT,
            exec_timeout: EXEC_TIMEOUT,
            batch_timeout: BATCH_TIMEOUT,
        }
    }
}

impl RenderBudget {
    fn begin_call(&mut self, op_timeout: Duration) -> Result<Duration, DbError> {
        if self.calls_used >= self.max_calls {
            return Err(DbError::BudgetExceeded(format!(
                "it can call the database {} times at most for each drawing",
                self.max_calls
            )));
        }
        let Some(left) = self.max_time.checked_sub(self.time_used) else {
            return Err(DbError::BudgetExceeded(
                "database calls took too long for one drawing".to_owned(),
            ));
        };
        if left.is_zero() {
            return Err(DbError::BudgetExceeded(
                "database calls took too long for one drawing".to_owned(),
            ));
        }
        self.calls_used += 1;
        Ok(op_timeout.min(left))
    }

    fn record_elapsed(&mut self, elapsed: Duration) {
        self.time_used = self.time_used.saturating_add(elapsed);
    }

    fn remaining_bytes(&self) -> usize {
        self.max_bytes.saturating_sub(self.bytes_used)
    }

    fn check_bytes(&self, bytes: usize) -> Result<(), DbError> {
        if self.bytes_used.saturating_add(bytes) > self.max_bytes {
            return Err(DbError::LimitExceeded(format!(
                "database results exceeded {} KB for one drawing",
                self.max_bytes / 1024
            )));
        }
        Ok(())
    }

    fn record_bytes(&mut self, bytes: usize) -> Result<(), DbError> {
        self.check_bytes(bytes)?;
        self.bytes_used = self.bytes_used.saturating_add(bytes);
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database migration failed at step {step}: {why}")]
    MigrationStep { step: usize, why: String },
    #[error("database migration left rows that point at nothing")]
    DanglingForeignKeys,
    #[error("database schema no longer matches its migrations")]
    SchemaMismatch,
    #[error("database version is newer than the extension's migrations")]
    Downgrade,
    #[error("database operation timed out")]
    TimedOut,
    #[error("database operation was cancelled")]
    Cancelled,
    #[error("database connection is closed")]
    Closed,
    #[error("{0}")]
    BudgetExceeded(String),
    #[error("{0}")]
    LimitExceeded(String),
    #[error("{0}")]
    InvalidQuery(String),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database file error: {0}")]
    Io(#[from] io::Error),
}

enum InternalMigrate {
    SchemaMismatch,
    Downgrade,
    Dangling,
    Cancelled,
    Step { step: usize, why: String },
    Sqlite(rusqlite::Error),
}

impl From<rusqlite::Error> for InternalMigrate {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<RunError> for InternalMigrate {
    fn from(error: RunError) -> Self {
        match error {
            RunError::TooNew => Self::Downgrade,
            RunError::Dangling => Self::Dangling,
            RunError::Step { step, why } => Self::Step {
                step,
                why: why.to_string(),
            },
            RunError::Sqlite(error) => Self::Sqlite(error),
        }
    }
}

fn is_corrupt_error(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

fn should_recreate(error: &DbError) -> bool {
    match error {
        DbError::SchemaMismatch | DbError::Downgrade => true,
        DbError::Sqlite(sqlite) => is_corrupt_error(sqlite),
        _ => false,
    }
}

pub fn remove_db_files(path: &Path) -> io::Result<()> {
    for suffix in BESIDE {
        let mut side = path.as_os_str().to_os_string();
        side.push(suffix);
        remove_if_exists(Path::new(&side))?;
    }
    remove_if_exists(path)
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(unix)]
fn prepare_file_path(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let mode = fs::metadata(path)?.permissions().mode() & 0o777;
            if mode != 0o600 {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}

#[cfg(not(unix))]
fn prepare_file_path(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

fn step_hash(step: &MigrationStep<'_>) -> String {
    let mut hasher = Sha256::new();
    hasher.update((step.name.len() as u64).to_le_bytes());
    hasher.update(step.name.as_bytes());
    hasher.update((step.sql.len() as u64).to_le_bytes());
    hasher.update(step.sql.as_bytes());
    hasher
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

struct ActiveOp {
    until: Option<Instant>,
    cancel: Option<Arc<Cancellation>>,
}

struct DeadlineState {
    active: Mutex<ActiveOp>,
    expired: AtomicBool,
}

impl DeadlineState {
    fn new() -> Self {
        Self {
            active: Mutex::new(ActiveOp {
                until: None,
                cancel: None,
            }),
            expired: AtomicBool::new(false),
        }
    }

    fn arm(
        self: &Arc<Self>,
        timeout: Duration,
        cancel: Option<&Arc<Cancellation>>,
    ) -> DeadlineGuard {
        self.expired.store(false, Ordering::SeqCst);
        let mut active = self.active.lock().unwrap();
        active.until = Some(Instant::now() + timeout);
        active.cancel = cancel.cloned();
        DeadlineGuard {
            state: Arc::clone(self),
        }
    }

    fn was_expired(&self) -> bool {
        self.expired.load(Ordering::SeqCst)
    }
}

struct DeadlineGuard {
    state: Arc<DeadlineState>,
}

impl Drop for DeadlineGuard {
    fn drop(&mut self) {
        let mut active = self.state.active.lock().unwrap();
        active.until = None;
        active.cancel = None;
    }
}

fn check_cancelled(cancel: Option<&Arc<Cancellation>>) -> Result<(), DbError> {
    if cancel.is_some_and(|c| c.is_cancelled()) {
        return Err(DbError::Cancelled);
    }
    Ok(())
}

struct OpenConn {
    conn: Connection,
    policy: PolicyHandle,
    deadline: Arc<DeadlineState>,
}

impl OpenConn {
    fn open(path: Option<&Path>) -> Result<Self, DbError> {
        let (mut conn, is_memory) = match path {
            Some(path) => {
                prepare_file_path(path)?;
                let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
                    | OpenFlags::SQLITE_OPEN_CREATE
                    | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                (Connection::open_with_flags(path, flags)?, false)
            }
            None => (Connection::open_in_memory()?, true),
        };
        let policy = harden_connection(&mut conn, is_memory)?;
        let deadline = Arc::new(DeadlineState::new());
        let seen = Arc::clone(&deadline);
        conn.progress_handler(
            PROGRESS_STEPS,
            Some(move || {
                let (is_cancelled, is_late) = {
                    let active = seen.active.lock().unwrap();
                    let is_cancelled = active.cancel.as_ref().is_some_and(|c| c.is_cancelled());
                    let is_late = active.until.is_some_and(|at| Instant::now() >= at);
                    (is_cancelled, is_late)
                };
                if is_cancelled {
                    return true;
                }
                if is_late {
                    seen.expired.store(true, Ordering::SeqCst);
                    return true;
                }
                false
            }),
        )?;
        Ok(Self {
            conn,
            policy,
            deadline,
        })
    }
}

pub struct ExtensionDb {
    path: Option<PathBuf>,
    open: Option<OpenConn>,
    interrupt: Arc<SlotInterrupt>,
}

impl std::fmt::Debug for ExtensionDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtensionDb")
            .field("path", &self.path)
            .finish()
    }
}

impl ExtensionDb {
    pub fn open_file(path: &Path, steps: &[MigrationStep<'_>]) -> Result<Self, DbError> {
        Self::open_file_cancellable(path, steps, None)
    }

    pub fn open_file_cancellable(
        path: &Path,
        steps: &[MigrationStep<'_>],
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<Self, DbError> {
        check_cancelled(cancel)?;
        match Self::open_once(Some(path), steps, cancel) {
            Ok(db) => Ok(db),
            Err(error) if should_recreate(&error) => {
                check_cancelled(cancel)?;
                remove_db_files(path)?;
                Self::open_once(Some(path), steps, cancel)
            }
            Err(error) => Err(error),
        }
    }

    pub fn open_memory(steps: &[MigrationStep<'_>]) -> Result<Self, DbError> {
        Self::open_once(None, steps, None)
    }

    fn open_once(
        path: Option<&Path>,
        steps: &[MigrationStep<'_>],
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<Self, DbError> {
        check_cancelled(cancel)?;
        let open = OpenConn::open(path)?;
        let interrupt = Arc::new(SlotInterrupt::new(open.conn.get_interrupt_handle()));
        let mut db = Self {
            path: path.map(Path::to_path_buf),
            open: Some(open),
            interrupt,
        };
        db.run_migrations(steps, cancel)?;
        Ok(db)
    }

    pub fn validate_migrations(steps: &[MigrationStep<'_>]) -> Result<(), DbError> {
        let _ = Self::open_memory(steps)?;
        Ok(())
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn interrupt_slot(&self) -> Arc<SlotInterrupt> {
        Arc::clone(&self.interrupt)
    }

    pub fn version(&self) -> Result<usize, DbError> {
        let open = self.open.as_ref().ok_or(DbError::Closed)?;
        let version = user_version(&open.conn)?;
        usize::try_from(version).map_err(|_| DbError::SchemaMismatch)
    }

    pub fn migrate(
        &mut self,
        steps: &[MigrationStep<'_>],
        recreate_on_mismatch: bool,
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<(), DbError> {
        match self.run_migrations(steps, cancel) {
            Ok(()) => Ok(()),
            Err(error) if recreate_on_mismatch && should_recreate(&error) => {
                self.recreate_and_migrate(steps, cancel)
            }
            Err(error) => Err(error),
        }
    }

    fn recreate_and_migrate(
        &mut self,
        steps: &[MigrationStep<'_>],
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<(), DbError> {
        check_cancelled(cancel)?;
        self.interrupt.clear_handle();
        self.open = None;
        if let Some(path) = &self.path {
            remove_db_files(path)?;
        }
        let fresh = OpenConn::open(self.path.as_deref())?;
        self.interrupt
            .replace_handle(fresh.conn.get_interrupt_handle());
        self.open = Some(fresh);
        self.run_migrations(steps, cancel)
    }

    fn run_migrations(
        &mut self,
        steps: &[MigrationStep<'_>],
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<(), DbError> {
        self.run_migrations_within(steps, MIGRATE_TIMEOUT, cancel)
    }

    fn run_migrations_within(
        &mut self,
        steps: &[MigrationStep<'_>],
        timeout: Duration,
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<(), DbError> {
        check_cancelled(cancel)?;
        let _arm = match cancel {
            Some(cancel) => Some(
                cancel
                    .arm(&self.interrupt)
                    .map_err(|()| DbError::Cancelled)?,
            ),
            None => None,
        };
        let open = self.open.as_mut().ok_or(DbError::Closed)?;
        let policy = open.policy.clone();
        let deadline = Arc::clone(&open.deadline);
        let ran = with_foreign_keys_disabled(&mut open.conn, |conn| {
            let _deadline = deadline.arm(timeout, cancel);
            run_in_transaction(
                conn,
                steps.len(),
                |tx, done| {
                    if cancel.is_some_and(|c| c.is_cancelled()) {
                        return Err(InternalMigrate::Cancelled);
                    }
                    verify_recorded_migrations(tx, steps, done)
                },
                |tx, at| {
                    if cancel.is_some_and(|c| c.is_cancelled()) {
                        return Err("cancelled".into());
                    }
                    if deadline.was_expired() {
                        return Err("timed out".into());
                    }
                    {
                        let _mode = policy.enter(PolicyMode::Migrate);
                        tx.execute_batch(steps[at].sql)?;
                    }
                    if tx.is_autocommit() {
                        return Err("it ended the transaction, which isn't its own".into());
                    }
                    let hash = step_hash(&steps[at]);
                    tx.execute(
                        "INSERT INTO _meh_migrations (step, sha256) VALUES (?1, ?2)",
                        ((at + 1) as i64, hash),
                    )?;
                    if cancel.is_some_and(|c| c.is_cancelled()) {
                        return Err("cancelled".into());
                    }
                    Ok(())
                },
            )
        });
        match ran {
            Ok(_) => Ok(()),
            Err(InternalMigrate::SchemaMismatch) => Err(DbError::SchemaMismatch),
            Err(InternalMigrate::Downgrade) => Err(DbError::Downgrade),
            Err(InternalMigrate::Dangling) => Err(DbError::DanglingForeignKeys),
            Err(InternalMigrate::Cancelled) => Err(DbError::Cancelled),
            Err(InternalMigrate::Step { step, why }) => {
                if cancel.is_some_and(|c| c.is_cancelled()) {
                    return Err(DbError::Cancelled);
                }
                if deadline.was_expired() {
                    return Err(DbError::TimedOut);
                }
                Err(DbError::MigrationStep { step, why })
            }
            Err(InternalMigrate::Sqlite(error)) => Err(classify_sqlite(&deadline, error, cancel)),
        }
    }

    pub fn query(
        &mut self,
        sql: &str,
        params: &[SqlValue],
        budget: &mut RenderBudget,
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<Vec<SqlRow>, DbError> {
        check_cancelled(cancel)?;
        let timeout = budget.begin_call(budget.query_timeout)?;
        let _arm = match cancel {
            Some(cancel) => Some(
                cancel
                    .arm(&self.interrupt)
                    .map_err(|()| DbError::Cancelled)?,
            ),
            None => None,
        };
        let open = self.open.as_mut().ok_or(DbError::Closed)?;
        let started = Instant::now();
        let deadline = Arc::clone(&open.deadline);
        let _deadline = deadline.arm(timeout, cancel);
        let _mode = open.policy.enter(PolicyMode::RuntimeRead);
        let remaining_render_bytes = budget.remaining_bytes();
        let result = (|| {
            let mut stmt = open
                .conn
                .prepare(sql)
                .map_err(|err| classify_prepare(&deadline, err, cancel))?;
            if stmt.column_count() == 0 {
                return Err(DbError::InvalidQuery(
                    "query() expects a statement that returns rows".to_owned(),
                ));
            }
            read_rows(
                &mut stmt,
                params,
                budget.max_rows_per_query,
                budget.max_bytes_per_query.min(remaining_render_bytes),
                budget.max_bytes_per_query,
            )
            .map_err(|err| classify_exec(&deadline, err, cancel))
        })();
        drop(_mode);
        drop(_deadline);
        budget.record_elapsed(started.elapsed());
        let (rows, bytes) = result?;
        check_cancelled(cancel)?;
        budget.record_bytes(bytes)?;
        Ok(rows)
    }

    pub fn exec(
        &mut self,
        sql: &str,
        params: &[SqlValue],
        budget: &mut RenderBudget,
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<SqlWrite, DbError> {
        check_cancelled(cancel)?;
        let timeout = budget.begin_call(budget.exec_timeout)?;
        let _arm = match cancel {
            Some(cancel) => Some(
                cancel
                    .arm(&self.interrupt)
                    .map_err(|()| DbError::Cancelled)?,
            ),
            None => None,
        };
        let open = self.open.as_mut().ok_or(DbError::Closed)?;
        let started = Instant::now();
        let deadline = Arc::clone(&open.deadline);
        let policy = open.policy.clone();
        let _deadline = deadline.arm(timeout, cancel);
        let result = (|| {
            let tx = open
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| classify_sqlite(&deadline, err, cancel))?;
            let changes = {
                let _mode = policy.enter(PolicyMode::RuntimeWrite);
                let mut stmt = tx
                    .prepare(sql)
                    .map_err(|err| classify_prepare(&deadline, err, cancel))?;
                if stmt.column_count() > 0 {
                    return Err(DbError::InvalidQuery(
                        "use query() or batch() for statements that return rows".to_owned(),
                    ));
                }
                stmt.execute(rusqlite::params_from_iter(params.iter()))
                    .map_err(|err| classify_sqlite(&deadline, err, cancel))?
            };
            if tx.is_autocommit() {
                return Err(DbError::InvalidQuery(
                    "statement ended the host transaction".to_owned(),
                ));
            }
            check_cancelled(cancel)?;
            tx.commit()
                .map_err(|err| classify_sqlite(&deadline, err, cancel))?;
            Ok(SqlWrite {
                changes: changes as u64,
            })
        })();
        drop(_deadline);
        budget.record_elapsed(started.elapsed());
        result
    }

    pub fn batch(
        &mut self,
        statements: &[SqlStatement],
        budget: &mut RenderBudget,
        cancel: Option<&Arc<Cancellation>>,
    ) -> Result<Vec<SqlBatchResult>, DbError> {
        check_cancelled(cancel)?;
        if statements.len() > MAX_STATEMENTS_PER_BATCH {
            return Err(DbError::LimitExceeded(format!(
                "batch can run at most {MAX_STATEMENTS_PER_BATCH} statements at once"
            )));
        }
        let timeout = budget.begin_call(budget.batch_timeout)?;
        if statements.is_empty() {
            return Ok(vec![]);
        }
        let _arm = match cancel {
            Some(cancel) => Some(
                cancel
                    .arm(&self.interrupt)
                    .map_err(|()| DbError::Cancelled)?,
            ),
            None => None,
        };
        let open = self.open.as_mut().ok_or(DbError::Closed)?;
        let started = Instant::now();
        let deadline = Arc::clone(&open.deadline);
        let policy = open.policy.clone();
        let _deadline = deadline.arm(timeout, cancel);
        let mut cumulative_bytes = 0usize;
        let max_batch_bytes = budget.remaining_bytes();
        let result = (|| {
            let tx = open
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| classify_sqlite(&deadline, err, cancel))?;
            let mut results = Vec::with_capacity(statements.len());
            for entry in statements {
                check_cancelled(cancel)?;
                let item = {
                    let _mode = policy.enter(PolicyMode::RuntimeWrite);
                    let mut stmt = tx
                        .prepare(&entry.sql)
                        .map_err(|err| classify_prepare(&deadline, err, cancel))?;
                    if stmt.column_count() > 0 {
                        let allowed = budget
                            .max_bytes_per_query
                            .min(max_batch_bytes.saturating_sub(cumulative_bytes));
                        let (rows, bytes) = read_rows(
                            &mut stmt,
                            &entry.params,
                            budget.max_rows_per_query,
                            allowed,
                            budget.max_bytes_per_query,
                        )
                        .map_err(|err| classify_exec(&deadline, err, cancel))?;
                        cumulative_bytes = cumulative_bytes.saturating_add(bytes);
                        SqlBatchResult::Rows { rows }
                    } else {
                        let changes = stmt
                            .execute(rusqlite::params_from_iter(entry.params.iter()))
                            .map_err(|err| classify_sqlite(&deadline, err, cancel))?;
                        SqlBatchResult::Write(SqlWrite {
                            changes: changes as u64,
                        })
                    }
                };
                if tx.is_autocommit() {
                    return Err(DbError::InvalidQuery(
                        "statement ended the host transaction".to_owned(),
                    ));
                }
                results.push(item);
            }
            budget.check_bytes(cumulative_bytes)?;
            check_cancelled(cancel)?;
            tx.commit()
                .map_err(|err| classify_sqlite(&deadline, err, cancel))?;
            Ok(results)
        })();
        drop(_deadline);
        budget.record_elapsed(started.elapsed());
        let results = result?;
        budget.record_bytes(cumulative_bytes)?;
        Ok(results)
    }
}

fn classify_sqlite(
    deadline: &DeadlineState,
    error: rusqlite::Error,
    cancel: Option<&Arc<Cancellation>>,
) -> DbError {
    if matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::OperationInterrupted)
    ) {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            return DbError::Cancelled;
        }
        if deadline.was_expired() {
            return DbError::TimedOut;
        }
    }
    DbError::Sqlite(error)
}

fn classify_prepare(
    deadline: &DeadlineState,
    error: rusqlite::Error,
    cancel: Option<&Arc<Cancellation>>,
) -> DbError {
    match error {
        rusqlite::Error::MultipleStatement => {
            DbError::InvalidQuery("only one SQL statement is allowed per call".to_owned())
        }
        rusqlite::Error::Empty => DbError::InvalidQuery("SQL statement is empty".to_owned()),
        other => classify_sqlite(deadline, other, cancel),
    }
}

fn classify_exec(
    deadline: &DeadlineState,
    error: DbError,
    cancel: Option<&Arc<Cancellation>>,
) -> DbError {
    match error {
        DbError::Sqlite(sqlite) => classify_sqlite(deadline, sqlite, cancel),
        other => other,
    }
}

fn verify_recorded_migrations(
    tx: &Transaction,
    steps: &[MigrationStep<'_>],
    done: usize,
) -> Result<(), InternalMigrate> {
    let create = format!(
        "CREATE TABLE IF NOT EXISTS {MIGRATIONS_TABLE} (
            step INTEGER PRIMARY KEY,
            sha256 TEXT NOT NULL
        ) STRICT;"
    );
    tx.execute_batch(&create)?;
    let recorded = {
        let query = format!("SELECT step, sha256 FROM {MIGRATIONS_TABLE} ORDER BY step");
        let mut stmt = tx.prepare(&query)?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if recorded.len() != done {
        return Err(InternalMigrate::SchemaMismatch);
    }
    for (index, (step_num, sha256)) in recorded.into_iter().enumerate() {
        let expected_step = (index + 1) as i64;
        if step_num != expected_step || sha256 != step_hash(&steps[index]) {
            return Err(InternalMigrate::SchemaMismatch);
        }
    }
    Ok(())
}

struct ByteLimitWriter {
    written: usize,
    limit: usize,
}

impl io::Write for ByteLimitWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let next = self.written.saturating_add(buf.len());
        if next > self.limit {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "byte limit"));
        }
        self.written = next;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn byte_limit_error(per_query_bytes: usize, max_bytes: usize) -> DbError {
    let message = if max_bytes >= per_query_bytes {
        format!("query result exceeded {} KB", per_query_bytes / 1024)
    } else {
        "database results exceeded the byte limit for one drawing".to_owned()
    };
    DbError::LimitExceeded(message)
}

fn read_rows(
    stmt: &mut Statement<'_>,
    params: &[SqlValue],
    max_rows: usize,
    max_bytes: usize,
    per_query_bytes: usize,
) -> Result<(Vec<SqlRow>, usize), DbError> {
    let names = check_column_names(stmt.column_names()).map_err(DbError::InvalidQuery)?;
    let key_lens: Vec<usize> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let quoted = serde_json::to_string(name).map_or(name.len() + 2, |s| s.len());
            quoted + 1 + usize::from(index > 0)
        })
        .collect();
    let mut rows_iter = stmt.query(rusqlite::params_from_iter(params.iter()))?;
    let mut out = Vec::new();
    let mut bytes = 2usize;
    if bytes > max_bytes {
        return Err(byte_limit_error(per_query_bytes, max_bytes));
    }
    while let Some(row) = rows_iter.next()? {
        if out.len() >= max_rows {
            return Err(DbError::LimitExceeded(format!(
                "query returned more than {max_rows} rows"
            )));
        }
        let mut next_bytes = bytes
            .saturating_add(2)
            .saturating_add(usize::from(!out.is_empty()));
        if next_bytes > max_bytes {
            return Err(byte_limit_error(per_query_bytes, max_bytes));
        }
        let mut map = Map::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            next_bytes = next_bytes.saturating_add(key_lens[index]);
            if next_bytes > max_bytes {
                return Err(byte_limit_error(per_query_bytes, max_bytes));
            }
            let raw = row.get_ref(index)?;
            if let ValueRef::Text(text) = raw
                && next_bytes.saturating_add(text.len()).saturating_add(2) > max_bytes
            {
                return Err(byte_limit_error(per_query_bytes, max_bytes));
            }
            let value = decode_value(raw).map_err(DbError::InvalidQuery)?;
            let mut writer = ByteLimitWriter {
                written: next_bytes,
                limit: max_bytes,
            };
            serde_json::to_writer(&mut writer, &value)
                .map_err(|_| byte_limit_error(per_query_bytes, max_bytes))?;
            next_bytes = writer.written;
            map.insert(name.clone(), value);
        }
        bytes = next_bytes;
        out.push(map);
    }
    Ok((out, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const STEP_1: MigrationStep<'static> = MigrationStep {
        name: "001_init.sql",
        sql: "CREATE TABLE lists (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL
            );
            CREATE TABLE items (
                id INTEGER PRIMARY KEY,
                list_id INTEGER NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
                payload TEXT NOT NULL
            );
            CREATE INDEX idx_items_list ON items(list_id);",
    };

    const STEP_2: MigrationStep<'static> = MigrationStep {
        name: "002_rebuild_and_alter.sql",
        sql: "ALTER TABLE lists ADD COLUMN color TEXT;
            CREATE TABLE lists_new (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                color TEXT NOT NULL DEFAULT 'blue'
            );
            INSERT INTO lists_new (id, name, color) SELECT id, name, COALESCE(color, 'blue') FROM lists;
            DROP TABLE lists;
            ALTER TABLE lists_new RENAME TO lists;",
    };

    #[test]
    fn migrations_support_ddl_alter_rebuild_and_cascade_foreign_keys() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("ext.db");
        let mut db = ExtensionDb::open_file(&path, &[STEP_1]).unwrap();
        assert_eq!(db.version().unwrap(), 1);
        let mut budget = RenderBudget::default();
        db.exec(
            "INSERT INTO lists (id, name) VALUES (?1, ?2)",
            &[SqlValue::Integer(1), SqlValue::Text("work".into())],
            &mut budget,
            None,
        )
        .unwrap();
        db.exec(
            "INSERT INTO items (id, list_id, payload) VALUES (?1, ?2, ?3)",
            &[
                SqlValue::Integer(10),
                SqlValue::Integer(1),
                SqlValue::Text(r#"{"tags":["a","b"]}"#.into()),
            ],
            &mut budget,
            None,
        )
        .unwrap();

        db.migrate(&[STEP_1, STEP_2], true, None).unwrap();
        assert_eq!(db.version().unwrap(), 2);

        let rows = db
            .query("SELECT id, name, color FROM lists", &[], &mut budget, None)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["color"], json!("blue"));

        let extracted = db
            .query(
                "SELECT json_extract(payload, '$.tags[0]') AS first_tag FROM items",
                &[],
                &mut budget,
                None,
            )
            .unwrap();
        assert_eq!(extracted[0]["first_tag"], json!("a"));

        let each = db
            .query(
                "SELECT je.value AS tag FROM items, json_each(items.payload, '$.tags') AS je ORDER BY je.key",
                &[],
                &mut budget,
                None,
            )
            .unwrap();
        let tags: Vec<_> = each
            .iter()
            .map(|row| row["tag"].as_str().unwrap())
            .collect();
        assert_eq!(tags, ["a", "b"]);

        let deleted = db
            .exec("DELETE FROM lists WHERE id = 1", &[], &mut budget, None)
            .unwrap();
        assert_eq!(deleted.changes, 1);
        let remaining = db
            .query(
                "SELECT COUNT(*) AS count FROM items",
                &[],
                &mut budget,
                None,
            )
            .unwrap();
        assert_eq!(remaining[0]["count"], json!(0));
    }

    #[test]
    fn failed_migration_rolls_back_atomically() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("ext.db");
        let mut db = ExtensionDb::open_file(&path, &[STEP_1]).unwrap();
        let bad = MigrationStep {
            name: "002_bad.sql",
            sql: "CREATE TABLE partial (id INTEGER PRIMARY KEY);
                  INSERT INTO nonexistent VALUES (1);",
        };
        let err = db.migrate(&[STEP_1, bad], true, None).unwrap_err();
        assert!(
            matches!(err, DbError::MigrationStep { step: 2, .. }),
            "{err}"
        );
        assert_eq!(db.version().unwrap(), 1);
        let mut budget = RenderBudget::default();
        let missing = db.query("SELECT * FROM partial", &[], &mut budget, None);
        assert!(missing.is_err());
    }

    #[test]
    fn policy_blocks_dangerous_sql_in_migrations_and_runtime() {
        for bad_sql in [
            "ATTACH DATABASE ':memory:' AS other;",
            "PRAGMA journal_mode = WAL;",
            "COMMIT;",
            "SAVEPOINT s1;",
            "CREATE TRIGGER t AFTER INSERT ON lists BEGIN SELECT 1; END;",
            "CREATE TEMP TABLE tmp (x INT);",
            "VACUUM INTO '/tmp/escape.db';",
            "SELECT load_extension('evil');",
            "SELECT * FROM _meh_migrations;",
            "DROP TABLE _meh_migrations;",
            "CREATE TABLE _meh_migrations (x INT);",
            "UPDATE sqlite_master SET sql = '' WHERE 1 = 1;",
            "UPDATE temp.sqlite_temp_master SET sql = '' WHERE 1 = 1;",
            "SELECT sqlite_source_id();",
            "SELECT sqlite_compileoption_get(0);",
        ] {
            let step = MigrationStep {
                name: "002_evil.sql",
                sql: bad_sql,
            };
            let result = ExtensionDb::open_memory(&[STEP_1, step]);
            assert!(result.is_err(), "migration should reject: {bad_sql}");
        }

        let mut db = ExtensionDb::open_memory(&[STEP_1]).unwrap();
        let mut budget = RenderBudget::default();
        for bad_query in [
            "SELECT * FROM _meh_migrations",
            "SELECT * FROM sqlite_schema",
            "SELECT * FROM sqlite_master",
            "INSERT INTO lists (name) VALUES ('x')",
            "PRAGMA user_version",
            "ATTACH DATABASE ':memory:' AS other",
            "VACUUM INTO '/tmp/escape.db'",
            "SELECT load_extension('evil')",
            "SELECT sqlite_source_id()",
            "SELECT 1; SELECT 2",
        ] {
            let res = db.query(bad_query, &[], &mut budget, None);
            assert!(res.is_err(), "query should reject: {bad_query}");
        }

        for bad_exec in [
            "CREATE TABLE sneaky (x INT)",
            "DROP TABLE lists",
            "DELETE FROM _meh_migrations",
            "INSERT INTO _meh_migrations VALUES (99, 'abc')",
            "PRAGMA foreign_keys = OFF",
            "COMMIT",
            "ROLLBACK",
            "SAVEPOINT x",
            "ATTACH DATABASE ':memory:' AS other",
            "VACUUM INTO '/tmp/escape.db'",
            "INSERT INTO lists (name) VALUES ('a'); INSERT INTO lists (name) VALUES ('b')",
        ] {
            let res = db.exec(bad_exec, &[], &mut budget, None);
            assert!(res.is_err(), "exec should reject: {bad_exec}");
        }
    }

    #[test]
    fn cache_recreates_on_edited_step_downgrade_or_corruption_but_not_on_transient_errors() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("ext.db");
        let mut db = ExtensionDb::open_file(&path, &[STEP_1, STEP_2]).unwrap();
        let mut budget = RenderBudget::default();
        db.exec(
            "INSERT INTO lists (id, name) VALUES (1, 'keep')",
            &[],
            &mut budget,
            None,
        )
        .unwrap();
        drop(db);

        let edited = MigrationStep {
            name: "001_init.sql",
            sql: "CREATE TABLE lists (id INTEGER PRIMARY KEY, name TEXT NOT NULL, extra INT);",
        };
        let mut db = ExtensionDb::open_file(&path, &[edited]).unwrap();
        let rows = db
            .query("SELECT COUNT(*) AS c FROM lists", &[], &mut budget, None)
            .unwrap();
        assert_eq!(rows[0]["c"], json!(0));
        assert_eq!(db.version().unwrap(), 1);
        drop(db);

        let mut db = ExtensionDb::open_file(&path, &[STEP_1, STEP_2]).unwrap();
        db.exec(
            "INSERT INTO lists (id, name) VALUES (1, 'v2')",
            &[],
            &mut budget,
            None,
        )
        .unwrap();
        db.migrate(&[STEP_1], true, None).unwrap();
        assert_eq!(db.version().unwrap(), 1);
        let rows = db
            .query("SELECT COUNT(*) AS c FROM lists", &[], &mut budget, None)
            .unwrap();
        assert_eq!(rows[0]["c"], json!(0));
        drop(db);

        fs::write(&path, b"not a valid sqlite database file at all").unwrap();
        let db = ExtensionDb::open_file(&path, &[STEP_1]).unwrap();
        assert_eq!(db.version().unwrap(), 1);
        drop(db);

        let mut db = ExtensionDb::open_file(&path, &[STEP_1]).unwrap();
        db.exec(
            "INSERT INTO lists (id, name) VALUES (7, 'survives_busy')",
            &[],
            &mut budget,
            None,
        )
        .unwrap();
        drop(db);

        let locker = Connection::open(&path).unwrap();
        locker.execute_batch("BEGIN EXCLUSIVE;").unwrap();
        let step_new = MigrationStep {
            name: "002_extra.sql",
            sql: "CREATE TABLE extra (id INTEGER PRIMARY KEY);",
        };
        let busy_err = ExtensionDb::open_file(&path, &[STEP_1, step_new]).unwrap_err();
        assert!(
            matches!(busy_err, DbError::Sqlite(ref e) if matches!(e.sqlite_error_code(), Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked))),
            "{busy_err}"
        );
        locker.execute_batch("ROLLBACK;").unwrap();
        drop(locker);

        let mut reopened = ExtensionDb::open_file(&path, &[STEP_1]).unwrap();
        let rows = reopened
            .query(
                "SELECT name FROM lists WHERE id = 7",
                &[],
                &mut budget,
                None,
            )
            .unwrap();
        assert_eq!(rows[0]["name"], json!("survives_busy"));
    }

    #[test]
    fn output_validation_rejects_blobs_unsafe_ints_and_duplicate_columns() {
        let mut db = ExtensionDb::open_memory(&[STEP_1]).unwrap();
        let mut budget = RenderBudget::default();

        let blob = db
            .query("SELECT X'deadbeef' AS b", &[], &mut budget, None)
            .unwrap_err();
        assert!(blob.to_string().contains("BLOB"), "{blob}");

        let huge = db
            .query("SELECT 9007199254740993 AS big", &[], &mut budget, None)
            .unwrap_err();
        assert!(huge.to_string().contains("CAST"), "{huge}");

        let dup = db
            .query("SELECT 1 AS a, 2 AS a", &[], &mut budget, None)
            .unwrap_err();
        assert!(dup.to_string().contains("duplicate column"), "{dup}");

        let safe_text = db
            .query(
                "SELECT CAST(9007199254740993 AS TEXT) AS big",
                &[],
                &mut budget,
                None,
            )
            .unwrap();
        assert_eq!(safe_text[0]["big"], json!("9007199254740993"));
    }

    #[test]
    fn resource_caps_enforce_rows_bytes_calls_and_batch_size() {
        let mut db = ExtensionDb::open_memory(&[STEP_1]).unwrap();
        let mut budget = RenderBudget {
            max_rows_per_query: 5,
            max_bytes_per_query: 200,
            max_bytes: 300,
            max_calls: 3,
            ..RenderBudget::default()
        };

        let too_many_rows = db
            .query(
                "WITH RECURSIVE c(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM c WHERE x < 10) SELECT x FROM c",
                &[],
                &mut budget,
                None,
            )
            .unwrap_err();
        assert!(
            too_many_rows.to_string().contains("more than 5 rows"),
            "{too_many_rows}"
        );

        let too_many_bytes = db
            .query(
                "SELECT printf('%.*c', 250, 'a') AS big",
                &[],
                &mut budget,
                None,
            )
            .unwrap_err();
        assert!(
            matches!(too_many_bytes, DbError::LimitExceeded(_)),
            "{too_many_bytes}"
        );

        let _ = db
            .query(
                "SELECT printf('%.*c', 150, 'b') AS s",
                &[],
                &mut budget,
                None,
            )
            .unwrap();
        let call_limit = db
            .query("SELECT 1 AS one", &[], &mut budget, None)
            .unwrap_err();
        assert!(
            matches!(call_limit, DbError::BudgetExceeded(_)),
            "{call_limit}"
        );

        let mut big_budget = RenderBudget::default();
        let too_many_stmts: Vec<_> = (0..=MAX_STATEMENTS_PER_BATCH)
            .map(|_| SqlStatement {
                sql: "SELECT 1 AS x".to_owned(),
                params: vec![],
            })
            .collect();
        let batch_err = db
            .batch(&too_many_stmts, &mut big_budget, None)
            .unwrap_err();
        assert!(
            matches!(batch_err, DbError::LimitExceeded(_)),
            "{batch_err}"
        );
    }

    #[test]
    fn cancelling_running_query_interrupts_it_without_affecting_next_owner() {
        let mut db = ExtensionDb::open_memory(&[STEP_1]).unwrap();
        let slot = db.interrupt_slot();
        let slot_bg = Arc::clone(&slot);
        let cancel = Arc::new(Cancellation::new());
        let cancel_bg = Arc::clone(&cancel);
        let handle = std::thread::spawn(move || {
            slot_bg.wait_armed();
            cancel_bg.cancel();
        });
        let mut budget = RenderBudget {
            query_timeout: Duration::from_secs(5),
            ..RenderBudget::default()
        };
        let slow = "WITH RECURSIVE c(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM c WHERE x < 50000000) SELECT COUNT(*) AS n FROM c";
        let err = db.query(slow, &[], &mut budget, Some(&cancel)).unwrap_err();
        handle.join().unwrap();
        assert!(matches!(err, DbError::Cancelled), "{err}");

        cancel.cancel();
        let next_cancel = Arc::new(Cancellation::new());
        let mut next_budget = RenderBudget::default();
        let ok = db
            .query(
                "SELECT 42 AS answer",
                &[],
                &mut next_budget,
                Some(&next_cancel),
            )
            .unwrap();
        assert_eq!(ok[0]["answer"], json!(42));
        drop(slot);
    }

    #[test]
    fn batch_is_atomic_on_error() {
        let mut db = ExtensionDb::open_memory(&[STEP_1]).unwrap();
        let mut budget = RenderBudget::default();
        let err = db
            .batch(
                &[
                    SqlStatement {
                        sql: "INSERT INTO lists (id, name) VALUES (1, 'first')".to_owned(),
                        params: vec![],
                    },
                    SqlStatement {
                        sql: "INSERT INTO lists (id, name) VALUES (1, 'dup')".to_owned(),
                        params: vec![],
                    },
                ],
                &mut budget,
                None,
            )
            .unwrap_err();
        assert!(matches!(err, DbError::Sqlite(_)), "{err}");
        let rows = db
            .query("SELECT COUNT(*) AS c FROM lists", &[], &mut budget, None)
            .unwrap();
        assert_eq!(rows[0]["c"], json!(0));
    }

    #[test]
    fn migrations_support_text_pk_unique_drop_column_autoincrement_and_analyze() {
        let step1 = MigrationStep {
            name: "001_sentry_like.sql",
            sql: "CREATE TABLE projects (
                    slug TEXT PRIMARY KEY,
                    org TEXT NOT NULL,
                    name TEXT NOT NULL,
                    legacy TEXT,
                    UNIQUE(org, name)
                );
                CREATE TABLE issue_tags (
                    issue_id TEXT NOT NULL,
                    tag_key TEXT NOT NULL,
                    tag_value TEXT NOT NULL,
                    PRIMARY KEY (issue_id, tag_key)
                );
                CREATE TABLE sync_log (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    note TEXT NOT NULL
                );
                ANALYZE;",
        };
        let step2 = MigrationStep {
            name: "002_drop_and_analyze.sql",
            sql: "ALTER TABLE projects DROP COLUMN legacy;
                  ANALYZE projects;",
        };
        let mut db = ExtensionDb::open_memory(&[step1, step2]).unwrap();
        assert_eq!(db.version().unwrap(), 2);
        let mut budget = RenderBudget::default();
        db.exec(
            "INSERT INTO projects (slug, org, name) VALUES (?1, ?2, ?3)",
            &[
                SqlValue::Text("web".into()),
                SqlValue::Text("acme".into()),
                SqlValue::Text("Web".into()),
            ],
            &mut budget,
            None,
        )
        .unwrap();
        let dup_unique = db.exec(
            "INSERT INTO projects (slug, org, name) VALUES ('web2', 'acme', 'Web')",
            &[],
            &mut budget,
            None,
        );
        assert!(dup_unique.is_err());

        db.exec(
            "INSERT INTO issue_tags (issue_id, tag_key, tag_value) VALUES ('i1', 'env', 'prod')",
            &[],
            &mut budget,
            None,
        )
        .unwrap();
        db.exec(
            "INSERT INTO sync_log (note) VALUES ('first')",
            &[],
            &mut budget,
            None,
        )
        .unwrap();
        db.exec(
            "INSERT INTO sync_log (note) VALUES ('second')",
            &[],
            &mut budget,
            None,
        )
        .unwrap();
        let logs = db
            .query(
                "SELECT id, note FROM sync_log ORDER BY id",
                &[],
                &mut budget,
                None,
            )
            .unwrap();
        assert_eq!(logs.len(), 2);
        assert_eq!(logs[0]["id"], json!(1));
        assert_eq!(logs[1]["id"], json!(2));

        let dropped_col = db.query("SELECT legacy FROM projects", &[], &mut budget, None);
        assert!(dropped_col.is_err());

        let bad_temp_alter = MigrationStep {
            name: "003_bad_temp.sql",
            sql: "ALTER TABLE temp.projects RENAME TO other;",
        };
        assert!(
            db.migrate(&[step1, step2, bad_temp_alter], false, None)
                .is_err()
        );
    }

    #[test]
    fn batch_rolls_back_when_result_exceeds_remaining_render_bytes() {
        let mut db = ExtensionDb::open_memory(&[STEP_1]).unwrap();
        let mut budget = RenderBudget {
            max_bytes: 20,
            max_bytes_per_query: 100,
            ..RenderBudget::default()
        };
        let _ = db
            .query("SELECT '123456789' AS a", &[], &mut budget, None)
            .unwrap();
        assert!(budget.remaining_bytes() < 2);

        let err = db
            .batch(
                &[
                    SqlStatement {
                        sql: "INSERT INTO lists (id, name) VALUES (1, 'must_rollback')".to_owned(),
                        params: vec![],
                    },
                    SqlStatement {
                        sql: "SELECT id FROM lists WHERE id = 999".to_owned(),
                        params: vec![],
                    },
                ],
                &mut budget,
                None,
            )
            .unwrap_err();
        assert!(matches!(err, DbError::LimitExceeded(_)), "{err}");

        let mut fresh_budget = RenderBudget::default();
        let rows = db
            .query(
                "SELECT COUNT(*) AS c FROM lists",
                &[],
                &mut fresh_budget,
                None,
            )
            .unwrap();
        assert_eq!(rows[0]["c"], json!(0));
    }

    #[test]
    fn cancelled_cold_open_and_failed_recreate_never_strand_memory_db() {
        let folder = meh_testing::TestDir::new();
        let cancelled_path = folder.join("never-created.db");
        let cancel = Arc::new(Cancellation::new());
        cancel.cancel();
        let err = ExtensionDb::open_file_cancellable(&cancelled_path, &[STEP_1], Some(&cancel))
            .unwrap_err();
        assert!(matches!(err, DbError::Cancelled), "{err}");
        assert!(!cancelled_path.exists());

        let blocked = folder.join("dir_then_file.db");
        let db = ExtensionDb::open_file(&blocked, &[STEP_1, STEP_2]).unwrap();
        drop(db);
        fs::remove_file(&blocked).unwrap();
        fs::create_dir(&blocked).unwrap();

        let recreated_path = folder.join("ok.db");
        let mut db = ExtensionDb::open_file(&recreated_path, &[STEP_1, STEP_2]).unwrap();
        db.path = Some(blocked.clone());
        let err = db.migrate(&[STEP_1], true, None).unwrap_err();
        assert!(matches!(err, DbError::Io(_)), "{err}");
        assert!(!db.is_open());

        let mut budget = RenderBudget::default();
        let after = db
            .query("SELECT 1 AS x", &[], &mut budget, None)
            .unwrap_err();
        assert!(matches!(after, DbError::Closed), "{after}");
    }

    #[test]
    fn wide_column_query_enforces_byte_limit_incrementally() {
        let mut db = ExtensionDb::open_memory(&[STEP_1]).unwrap();
        let mut budget = RenderBudget {
            max_bytes_per_query: 256,
            max_bytes: 512,
            ..RenderBudget::default()
        };
        let sql = "SELECT printf('%.*c', 120, 'a') AS c1, printf('%.*c', 120, 'b') AS c2, printf('%.*c', 120, 'c') AS c3";
        let err = db.query(sql, &[], &mut budget, None).unwrap_err();
        assert!(matches!(err, DbError::LimitExceeded(_)), "{err}");
    }

    #[test]
    fn migration_deadline_covers_foreign_key_check_with_no_pending_steps() {
        let mut db = ExtensionDb::open_memory(&[STEP_1]).unwrap();
        let mut budget = RenderBudget::default();
        db.exec(
            "INSERT INTO lists (id, name) VALUES (1, 'root')",
            &[],
            &mut budget,
            None,
        )
        .unwrap();
        let insert_many =
            "WITH RECURSIVE c(x) AS (VALUES(1) UNION ALL SELECT x + 1 FROM c WHERE x < 1000)
            INSERT INTO items (id, list_id, payload) SELECT x, 1, '{}' FROM c";
        db.exec(insert_many, &[], &mut budget, None).unwrap();

        let err = db
            .run_migrations_within(&[STEP_1], Duration::ZERO, None)
            .unwrap_err();
        assert!(matches!(err, DbError::TimedOut), "{err}");

        let fk_enforced: bool = db
            .open
            .as_ref()
            .unwrap()
            .conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        assert!(fk_enforced);
    }
}
