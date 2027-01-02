mod activity_trail;
mod artifacts;
mod compact_migration;
pub mod connector_names;
pub mod find;
pub mod inbox;
mod ledger;
pub mod output;
mod ports;
pub mod pull_requests;
mod reads;
mod repaired;
pub mod retention_queries;
#[cfg(test)]
mod schema_compat_tests;
mod search;
pub mod server_names;
pub mod sessions;
pub mod subthread_summary;
mod turns;
mod usage_backfill;

use crate::{
    habitat::{HabitatLocation, Worktree},
    log_error,
};
use inbox::{ItemChange, Told};
use meh_daemon_common::{
    blob_extraction::{ExtractedBlob, exceeds_inline_limit, extract, inline_blobs},
    disk_reserve::DiskReserve,
    home::Home,
    media::Previews,
    migrate::{Failure, MigrateError, Step, code, migrate},
    target_columns,
};
use meh_link::{
    api::Asks,
    shared::{Setup, limits::SystemLimits},
};
use meh_proto::{
    content::{Block, Data, INLINE_LIMIT, texts},
    event::{
        self, Event, EventKind, PermissionEnd, SecretRequest, StepStatus, Suggestion, TurnEnd,
    },
    id::{BlobId, DeviceId, PermissionId, ProjectId, ThreadId},
    thread::{ApplyError, Summary, ThreadTarget},
    usage_totals::UsageTotals,
};
use meh_thread::{
    Approval, ClientCursor, Edits, EventWakes, GoalTurns, Hold, Interrupt, ItsPullRequest,
    Question, RetryCounts, StaleReason, TurnAccounting, Withdraws,
};
use output::{Output, Printed, Stays, expiry::ExpiryState, migration, that_stayed};
pub use output::{STEPS as OUTPUT_STEPS, migration::MadeSmall};
pub use reads::{Reader, Reads};
use retention_queries::json;
use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::de::DeserializeOwned;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

const ADVANCED: &str = "advanced";
const DELETED: &str = "deleted";
const APART: &str = "apart";
const WHOLE_AT_ONCE: usize = 4 * 1024 * 1024;
const OUTPUT_APART: &str = "output-apart";
const MAY_START_AGAIN_FOR_MS: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no such thread")]
    NoThread,
    #[error(transparent)]
    Migrate(#[from] MigrateError),
    #[error(transparent)]
    Apply(#[from] ApplyError),
    #[error("the disk is full")]
    Full,
    #[error(transparent)]
    Sqlite(rusqlite::Error),
    #[error("stored event can't be read: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the agent has it already")]
    Taken,
    #[error("couldn't read or write what was printed: {0}")]
    Output(Failure),
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DiskFull) => Self::Full,
            _ => Self::Sqlite(error),
        }
    }
}

impl StoreError {
    pub fn may_pass(&self) -> bool {
        match self {
            Self::Full => true,
            Self::Sqlite(error) => output::may_pass(error.sqlite_error_code()),
            _ => false,
        }
    }
}

type Result<T> = std::result::Result<T, StoreError>;

const WAITS: Duration = Duration::from_secs(5);
const QUERIES_KEPT_READY: usize = 128;

pub const STEPS: [Step; 62] = [
    Step::Sql(
        "CREATE TABLE threads (
             id TEXT PRIMARY KEY,
             project TEXT NOT NULL,
             summary TEXT NOT NULL,
             local TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX threads_by_project ON threads (project);
         CREATE TABLE events (
             thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
             seq INTEGER NOT NULL,
             body TEXT NOT NULL,
             PRIMARY KEY (thread, seq)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE blobs (
             id TEXT PRIMARY KEY,
             thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
             mime TEXT NOT NULL,
             bytes BLOB NOT NULL
         ) STRICT;
         CREATE INDEX blobs_by_thread ON blobs (thread);
         CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)
             STRICT, WITHOUT ROWID;",
    ),
    code!(keep_whats_big_apart),
    Step::Sql(search::begin::TABLES),
    code!(search::begin::note_whats_there),
    Step::Sql(turns::TABLE),
    code!(turns::outline_whats_there),
    Step::Code("counted::count_whats_there", usage_backfill::backfill_usage),
    Step::Sql(inbox::migration_v1::STEP),
    code!(repaired::count_each_turn_once),
    code!(ledger::begin),
    Step::Sql(ledger::PARENTS),
    Step::Sql(inbox::migration_backfill::STEP),
    Step::Sql("DELETE FROM settings WHERE key = 'load-of-day'"),
    Step::Sql(ports::STEP),
    Step::Sql(pull_requests::STEP),
    Step::Sql(include_str!("store/connector_calls.sql")),
    Step::Sql(search::begin::WHO),
    Step::Sql(connector_names::STEP),
    Step::Sql(
        "CREATE TABLE tool_calls (
             thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
             id TEXT NOT NULL,
             answer TEXT NOT NULL,
             at_ms INTEGER NOT NULL,
             PRIMARY KEY (thread, id)
         ) STRICT, WITHOUT ROWID;",
    ),
    Step::Rewrite("smaller::make", compact_migration::make),
    Step::Sql(retention_queries::STEP),
    code!(turns::mark_those_with_nothing_for_you),
    code!(ledger::learn_when_each_rested),
    Step::Sql(KEEPS_AN_OLDER_MEHD_FROM_RUNNING_A_SANDBOXED_THREAD_OUTSIDE),
    code!(turns::rebuild_outlines),
    Step::Sql(pull_requests::EARLIER),
    code!(turns::keep_all_that_was_said),
    code!(keep_what_apps_were_given_apart),
    Step::Saves(&["Archived: unknown"]),
    Step::Saves(&["LivesIn: folder"]),
    Step::Sql("DROP TABLE connector_calls; DROP TABLE connector_days;"),
    Step::Sql("DELETE FROM settings WHERE key = 'models'"),
    Step::Sql(retention_queries::FAMILIES),
    Step::Saves(&["Archived: unused"]),
    Step::Saves(&["Body: secret"]),
    Step::Saves(&["Watched: commit", "Watched: pull_request", "Watched: run"]),
    Step::Saves(&["Archived: by_thread"]),
    Step::Saves(&["Account: provider"]),
    Step::Sql(artifacts::TABLE),
    Step::Code("things::list_whats_there", artifacts::backfill_artifacts),
    Step::Saves(&["Harness: string"]),
    Step::Sql(LISTS_ALL_IT_JUST_HEARD),
    Step::Sql(ledger::COUNTED),
    code!(ledger::count_what_each_did),
    Step::Saves(&["Extension: one_shape"]),
    Step::Saves(&["Extension: from_npm"]),
    Step::Sql(
        "CREATE TABLE commands (
             thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
             seq INTEGER NOT NULL,
             packed BLOB NOT NULL,
             PRIMARY KEY (thread, seq)
         ) STRICT;",
    ),
    Step::Sql(sessions::STEP),
    Step::Sql(sessions::OUTLIVE_THEIR_THREAD),
    Step::Sql(retention_queries::EXPIRED),
    Step::Sql(pull_requests::SEVERAL),
    Step::Sql(pull_requests::FIXING),
    Step::Saves(&[
        "Body: goal",
        "GoalEnd: cleared",
        "GoalEnd: dropped",
        "GoalEnd: met",
        "GoalEnd: unknown",
        "StuckBy: blocked",
        "StuckBy: failed",
        "StuckBy: no_progress",
        "StuckBy: turn_limit",
        "StuckBy: unknown",
    ]),
    Step::Saves(&["StuckBy: paused"]),
    Step::Saves(&[
        "ThingKind: chart",
        "ThingKind: drawing",
        "ThingKind: file",
        "ThingKind: page",
        "ThingKind: picture",
        "ThingKind: table",
        "ThingKind: text",
    ]),
    Step::Sql(include_str!("store/thread_targets.sql")),
    Step::Saves(&["LivesIn: space"]),
    Step::Saves(&[
        "ReplyPart: area",
        "ReplyPart: element",
        "ReplyPart: lines",
        "ReplyPart: mesh",
        "ReplyPart: prose",
        "ReplyPart: selection",
        "ReplyPart: spot",
        "ReplyPart: unknown",
        "ReplyTarget: block",
        "ReplyTarget: file",
        "ReplyTarget: message",
        "ReplyTarget: unknown",
    ]),
    Step::Saves(&[
        "ThreadTarget: chat",
        "ThreadTarget: project",
        "ThreadTarget: space",
    ]),
    Step::Sql(server_names::STEP),
    Step::Saves(&["Awaited: event"]),
    Step::Saves(&["Body: events"]),
];

const LISTS_ALL_IT_JUST_HEARD: &str = "
    UPDATE threads SET local = json_set(local, '$.just_heard',
        iif(local ->> '$.just_heard' IS NULL, json_array(), json_array(local ->> '$.just_heard')))
    WHERE json_valid(local);";

const KEEPS_AN_OLDER_MEHD_FROM_RUNNING_A_SANDBOXED_THREAD_OUTSIDE: &str = "
    ALTER TABLE threads ADD COLUMN lives_in ANY
    AS (iif(json_valid(local), local -> '$.lives_in', NULL)) VIRTUAL;";

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SavedRun {
    pub id: String,
    pub acked: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SavedToolCall {
    pub id: String,
    pub answer: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SavedOutcome {
    pub permission: PermissionId,
    pub end: PermissionEnd,
    pub note: String,
    pub for_the_agent: String,
    pub renews_agent: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default)]
pub struct Renewal {
    pub is_due: bool,
    pub announced_by: Vec<String>,
}

impl Renewal {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    pub fn is_awaited_by(&self, item: &str) -> bool {
        self.is_due && self.announced_by.iter().any(|id| id == item)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PlannedStart {
    pub thread: ThreadId,
    pub person: DeviceId,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Local {
    pub repo: PathBuf,
    #[serde(default)]
    pub is_chat: bool,
    pub worktree: Worktree,
    #[serde(default)]
    pub lives_in: HabitatLocation,
    pub session: Option<String>,
    #[serde(default)]
    pub is_new_session: bool,
    #[serde(default)]
    pub just_heard: Vec<String>,
    #[serde(default)]
    pub began_with: Option<String>,
    #[serde(default)]
    pub setup: Option<Setup>,
    #[serde(default)]
    pub made_with: Option<Setup>,
    #[serde(flatten)]
    pub hold: Hold,
    #[serde(default)]
    pub interrupt: Option<Interrupt>,
    #[serde(default)]
    pub edits: Edits,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub removed: bool,
    #[serde(default)]
    pub forgotten: bool,
    #[serde(default)]
    pub cleanup_failed: Option<(u64, String)>,
    #[serde(default)]
    pub cleaned_in_vain: Option<(u64, String)>,
    #[serde(default)]
    pub stuck_since_ms: Option<u64>,
    #[serde(default)]
    pub is_wanted_back: bool,
    #[serde(default)]
    pub titled: bool,
    #[serde(default)]
    pub agents_may_rename: bool,
    #[serde(default)]
    pub names_its_branch: bool,
    #[serde(default)]
    pub wakes: u32,
    #[serde(default, skip_serializing_if = "EventWakes::is_empty")]
    pub event_wakes: EventWakes,
    #[serde(default, skip_serializing_if = "GoalTurns::is_plain")]
    pub goal_turns: GoalTurns,
    #[serde(default, skip_serializing_if = "RetryCounts::is_empty")]
    pub tries: RetryCounts,
    #[serde(default)]
    pub new_task_is_settled: bool,
    #[serde(default)]
    pub cut_offs: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals_told: Vec<Approval>,
    #[serde(default, skip_serializing_if = "Renewal::is_none")]
    pub renewal: Renewal,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub started_suggestions: BTreeMap<String, PlannedStart>,
    #[serde(default)]
    pub starts_over: bool,
    #[serde(default)]
    pub counted: UsageTotals,
    #[serde(default, skip_serializing_if = "TurnAccounting::is_empty")]
    pub accounting: TurnAccounting,
    #[serde(default)]
    pub has_no_plans: bool,
    #[serde(default)]
    pub asks: Option<Question>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elicitation: Option<meh_proto::id::QuestionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_form: Option<meh_proto::id::QuestionId>,
    #[serde(default)]
    pub unshown: Option<Question>,
    #[serde(default)]
    pub withdraws: Option<Withdraws>,
    #[serde(default)]
    pub needs_secret: Option<SecretRequest>,
    #[serde(default)]
    pub unshown_secret: Option<SecretRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<meh_link::api::automations::AutomationRunContext>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unattended: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turn_unattended: bool,
    #[serde(default)]
    pub run: Option<SavedRun>,
    #[serde(default, skip_serializing_if = "ToldOfSpace::is_nothing")]
    pub told_of_space: ToldOfSpace,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub must_forget_secrets: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default)]
pub struct ToldOfSpace {
    pub inputs_rev: u64,
    pub are_overridden: bool,
}

impl ToldOfSpace {
    fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

impl Local {
    pub fn is_unattended_now(&self) -> bool {
        self.unattended || self.turn_unattended
    }

    pub fn holds_a_question(&self) -> bool {
        self.asks.is_some()
            || self.unshown.is_some()
            || self.needs_secret.is_some()
            || self.unshown_secret.is_some()
    }

    pub fn is_free_again(&mut self) {
        self.wakes = 0;
        self.event_wakes.hears_a_person();
        self.goal_turns = GoalTurns::default();
        self.tries.clear();
    }

    pub fn leave_session(&mut self) {
        (self.session, self.is_new_session) = (None, false);
        self.just_heard.clear();
        self.counted = UsageTotals::default();
    }
}

#[derive(Clone, Debug, Default)]
pub struct Change {
    pub events: Vec<EventKind>,
    pub form_answers: Vec<meh_proto::id::QuestionId>,
    pub local: Option<Local>,
    pub items: Vec<ItemChange>,
    pub pull_requests: Vec<ItsPullRequest>,
    pub tool_calls: Vec<SavedToolCall>,
    pub says_when_blocked: bool,
    pub turn_choice: Option<meh_proto::event::ModelChoice>,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
            && self.items.is_empty()
            && self.local.is_none()
            && self.pull_requests.is_empty()
            && self.tool_calls.is_empty()
            && self.turn_choice.is_none()
    }

    pub fn and(&mut self, next: Self) {
        let before = self.events.len();
        self.events.extend(next.events);
        self.form_answers.extend(next.form_answers);
        self.items
            .extend(next.items.into_iter().map(|item| match item {
                ItemChange::Put { item, shown_by } => ItemChange::Put {
                    item,
                    shown_by: shown_by.map(|by| by + before),
                },
                ItemChange::Show { id, by } => ItemChange::Show {
                    id,
                    by: by + before,
                },
                other => other,
            }));
        self.local = next.local.or(self.local.take());
        self.pull_requests.extend(next.pull_requests);
        self.tool_calls.extend(next.tool_calls);
        self.says_when_blocked |= next.says_when_blocked;
        self.turn_choice = next.turn_choice.or(self.turn_choice.take());
    }
}

pub struct Written {
    pub events: Vec<Event>,
    pub summary: Summary,
    pub local: Option<Local>,
    pub told: Option<Told>,
    pub handed: Vec<String>,
}

pub fn ends_a_turn(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::TurnFinished { .. } | EventKind::Archived { .. }
    )
}

pub struct Store {
    db: Connection,
    output: Output,
    home: Option<Home>,
    is_settled: bool,
    output_expiry: ExpiryState,
    disk_reserve: Option<DiskReserve>,
    marks: search::Marks,
    #[cfg(test)]
    breaks: Option<Breaks>,
}

#[cfg(test)]
pub type Breaks = Box<dyn FnMut() -> Option<StoreError> + Send>;

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?, Some(path))
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?, None)
    }

    fn of(db: Connection, path: Option<&Path>) -> Self {
        Self {
            output: path.map_or_else(Output::in_memory, Output::beside),
            db,
            home: None,
            is_settled: false,
            output_expiry: ExpiryState::default(),
            disk_reserve: path.map(DiskReserve::beside),
            marks: search::Marks::default(),
            #[cfg(test)]
            breaks: None,
        }
    }

    fn prepare(mut db: Connection, path: Option<&Path>) -> Result<Self> {
        db.busy_timeout(WAITS)?;
        db.set_prepared_statement_cache_capacity(QUERIES_KEPT_READY);
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "FULL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut db, path, &STEPS)?;
        ledger::renew_after_a_change(&db)?;
        let mut store = Self::of(db, path);
        let home = path.and_then(Path::parent);
        store.home = home.map(|home| Home(home.to_owned()));
        if store.setting(OUTPUT_APART)? {
            store.output.take_new();
        }
        let settled = store.settles();
        log_error("couldn't save that output is kept apart", settled);
        Ok(store)
    }

    pub fn reads(&self) -> Reads<'_> {
        Reads {
            db: &self.db,
            marks: &self.marks,
        }
    }

    pub fn reader(&self) -> Result<Option<Reader>> {
        let path = self.db.path().filter(|path| !path.is_empty());
        path.map(|path| Reader::open(Path::new(path))).transpose()
    }

    pub fn files(&self) -> Option<meh_daemon_common::files::Files> {
        self.home.as_ref().map(Home::files)
    }

    pub fn at_all_costs<T>(&mut self, write: impl Fn(&mut Self) -> Result<T>) -> Result<T> {
        match write(self) {
            Err(StoreError::Full)
                if self.disk_reserve.as_ref().is_some_and(DiskReserve::release) =>
            {
                write(self)
            }
            written => written,
        }
    }

    #[cfg(test)]
    pub fn after_each_commit(&mut self, mut then: impl FnMut() + Send + 'static) {
        let hook = move |_: &mut rusqlite::hooks::Wal, _| {
            then();
            Ok(())
        };
        self.db.wal_hook(Some(hook)).unwrap();
    }

    #[cfg(test)]
    pub fn breaks_when(&mut self, breaks: Breaks) {
        self.breaks = Some(breaks);
    }

    #[cfg(test)]
    pub fn fill(&self) {
        let pages: i64 = self
            .db
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .unwrap();
        self.limit(pages);
        for size in [3000, 300, 30, 3] {
            let key = |n| format!("fill-{size}-{n}");
            (0..).find(|n| self.set_setting(&key(*n), &"x".repeat(size)).is_err());
        }
    }

    #[cfg(test)]
    pub fn gives_up_on_locks(&self) {
        self.db.busy_timeout(Duration::ZERO).unwrap();
    }

    #[cfg(test)]
    pub fn limit(&self, pages: i64) {
        self.db
            .pragma_update_and_check(None, "max_page_count", pages, |_| Ok(()))
            .unwrap();
    }

    pub fn create(
        &mut self,
        thread: ThreadId,
        target: impl Into<ThreadTarget>,
        at_ms: u64,
        first: Vec<EventKind>,
        local: &Local,
    ) -> Result<Written> {
        let mut kinds = first.into_iter();
        let kind = kinds.next().ok_or(ApplyError::NotCreated)?;
        let first: Vec<_> = kinds.collect();
        if first.iter().any(has_files_apart) {
            migration::to_forget(&self.db, thread)?;
        }
        let created = Event {
            seq: 1,
            at_ms,
            kind,
        };
        let summary = Summary::start(&created)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let local = ports::with_its_port(&tx, thread, local)?;
        let [project, space, chat] = target_columns::write(target.into());
        tx.execute(
            "INSERT INTO threads (id, project, space, chat, summary, local)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                thread.to_string(),
                project,
                space,
                chat,
                serde_json::to_string(&summary)?,
                serde_json::to_string(&local)?
            ],
        )?;
        sessions::note(&tx, thread, &local)?;
        insert_event(&tx, thread, &created)?;
        search::note(&tx, thread, &created)?;
        let rest = Change {
            events: first,
            ..Change::default()
        };
        let mut written = write(&tx, &self.output, thread, at_ms, &rest)?;
        migration::is_forgotten(&tx, thread)?;
        tx.commit()?;
        written.events.insert(0, created);
        Ok(written)
    }

    #[cfg(test)]
    pub fn append(
        &mut self,
        thread: ThreadId,
        at_ms: u64,
        kind: EventKind,
    ) -> Result<(Event, Summary)> {
        let change = Change {
            events: vec![kind],
            ..Change::default()
        };
        let mut written = self.commit(thread, at_ms, &change)?;
        Ok((written.events.remove(0), written.summary))
    }

    pub fn commit(&mut self, thread: ThreadId, at_ms: u64, change: &Change) -> Result<Written> {
        #[cfg(test)]
        if let Some(error) = self.breaks.as_mut().and_then(|breaks| breaks()) {
            return Err(error);
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let written = write(&tx, &self.output, thread, at_ms, change)?;
        tx.commit()?;
        if change.events.contains(&EventKind::Expired) {
            self.output_expiry.reset_scan();
        }
        Ok(written)
    }

    pub fn too_late(
        &self,
        thread: ThreadId,
        seen: &ClientCursor,
        writer: DeviceId,
        still_asks: impl Fn(&EventKind) -> bool,
    ) -> Result<Option<StaleReason>> {
        let upto = i64::try_from(seen.upto).unwrap_or(i64::MAX);
        let since: Vec<Event> = self.reads().each(
            "SELECT body FROM events WHERE thread = ?1 AND seq > ?2
             AND body ->> '$.kind' IN ('user_message', 'archived', 'restored', 'asked',
                                       'secret_asked')
             ORDER BY seq",
            params![thread.to_string(), upto],
            |row| json(row, 0),
        )?;
        Ok(meh_thread::check_stale(
            &since,
            writer,
            &seen.messages,
            still_asks,
        ))
    }

    pub fn opened_after(&self, thread: ThreadId, after: u64, limit: usize) -> Result<Vec<Event>> {
        let (mut events, mut bytes, mut last) = (vec![], 0, after);
        while events.len() < limit
            && bytes < WHOLE_AT_ONCE
            && let Some(event) = self.opened(thread, last)?
        {
            last = event.seq;
            bytes += serde_json::to_string(&event)?.len();
            events.push(event);
        }
        Ok(events)
    }

    pub fn event_at(&self, thread: ThreadId, seq: u64) -> Result<Option<Event>> {
        if self.summary(thread)?.is_none() {
            return Err(StoreError::NoThread);
        }
        let mut query = self.db.prepare_cached(
            "SELECT body, body ->> ('$.' || ?3) IS NOT NULL FROM events
             WHERE thread = ?1 AND seq = ?2",
        )?;
        let its = params![thread.to_string(), seq as i64, APART];
        let found = query.query_row(its, |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
        });
        let Some((body, is_apart)) = found.optional()? else {
            return Ok(None);
        };
        self.reconstruct_event(thread, &body, is_apart).map(Some)
    }

    pub fn opened(&self, thread: ThreadId, after: u64) -> Result<Option<Event>> {
        if self.summary(thread)?.is_none() {
            return Err(StoreError::NoThread);
        }
        let mut query = self.db.prepare_cached(
            "SELECT body, body ->> ('$.' || ?3) IS NOT NULL FROM events
             WHERE thread = ?1 AND seq > ?2 ORDER BY seq LIMIT 1",
        )?;
        let its = params![thread.to_string(), after as i64, APART];
        let found = query.query_row(its, |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
        });
        let Some((body, is_apart)) = found.optional()? else {
            return Ok(None);
        };
        self.reconstruct_event(thread, &body, is_apart).map(Some)
    }

    fn reconstruct_event(&self, thread: ThreadId, body: &str, is_apart: bool) -> Result<Event> {
        let mut event: Event = serde_json::from_str(body)?;
        if !is_apart {
            self.gives_again(thread, &mut event)?;
            return Ok(event);
        }
        let printed = self.output.printed(thread, event.seq);
        if let Some(printed) = printed.map_err(StoreError::Output)? {
            return Ok(printed.back_in(event));
        }
        if let EventKind::Step(step) = &mut event.kind {
            match self.command(thread, event.seq)? {
                Some(Stays {
                    command,
                    is_all: true,
                }) => (step.subject, step.brief) = (command, None),
                stays => step.is_gone(stays.map(|its| its.command)),
            }
        }
        Ok(event)
    }

    fn command(&self, thread: ThreadId, seq: u64) -> Result<Option<Stays>> {
        let mut query = self
            .db
            .prepare_cached("SELECT packed FROM commands WHERE thread = ?1 AND seq = ?2")?;
        let its = params![thread.to_string(), seq.cast_signed()];
        let packed = query.query_row(its, |row| row.get::<_, Vec<u8>>(0));
        let stays = packed.optional()?.map(|packed| that_stayed(&packed));
        stays.transpose().map_err(StoreError::Output)
    }

    fn gives_again(&self, thread: ThreadId, event: &mut Event) -> Result<()> {
        let EventKind::Shown { content, .. } = &mut event.kind else {
            return Ok(());
        };
        for block in content {
            let Block::App {
                given: Some(given), ..
            } = block
            else {
                continue;
            };
            let Data::Blob { id, .. } = **given else {
                continue;
            };
            let Some((_, bytes)) = self.blob(id, thread)? else {
                continue;
            };
            **given = Data::Text(String::from_utf8_lossy(&bytes).into_owned());
            block.gives_again();
        }
        Ok(())
    }

    pub fn last_message(&self, thread: ThreadId) -> Result<Option<String>> {
        last_message(&self.db, thread)
    }

    pub fn last_of(&self, thread: ThreadId, kind: &str) -> Result<Option<Event>> {
        last_of(&self.db, thread, kind)
    }

    pub fn a_person_reopened(&self, thread: ThreadId) -> Result<bool> {
        let mut query = self.db.prepare_cached(
            "SELECT EXISTS (
                 SELECT 1 FROM events WHERE thread = ?1
                 AND (body ->> '$.kind' = 'restored'
                      OR body ->> '$.kind' = 'user_message' AND body ->> '$.device' IS NOT NULL)
                 AND seq > (SELECT max(seq) FROM events
                            WHERE thread = ?1 AND body ->> '$.kind' = 'archived'))",
        )?;
        Ok(query.query_row([thread.to_string()], |row| row.get(0))?)
    }

    pub fn how_it_ended(&self, thread: ThreadId, id: &str) -> Result<Option<EventKind>> {
        let mut query = self.db.prepare_cached(
            "SELECT body FROM events WHERE thread = ?1
             AND body ->> '$.kind' IN ('answered', 'question_withdrawn', 'suggestion_over',
                                       'secret_given', 'secret_declined')
             AND body ->> '$.id' = ?2 ORDER BY seq DESC LIMIT 1",
        )?;
        let row = |row: &rusqlite::Row<'_>| row.get::<_, String>(0);
        let body = query.query_row([&thread.to_string(), id], row).optional()?;
        let event = body.map(|body| serde_json::from_str::<Event>(&body));
        Ok(event.transpose()?.map(|event| event.kind))
    }

    pub fn suggestions(&self, thread: ThreadId) -> Result<Vec<(u64, Suggestion)>> {
        let events: Vec<Event> = self.reads().each(
            "SELECT body FROM events WHERE thread = ?1
             AND body ->> '$.kind' IN ('suggested', 'suggestion_over') ORDER BY seq",
            [thread.to_string()],
            |row| json(row, 0),
        )?;
        let mut open = vec![];
        for event in events {
            match event.kind {
                EventKind::Suggested(suggestion) => open.push((event.seq, suggestion)),
                EventKind::SuggestionOver { id, .. } => open.retain(|(_, its)| its.id != id),
                _ => {}
            }
        }
        Ok(open)
    }

    pub fn unfinished_steps(&self, thread: ThreadId) -> Result<Vec<String>> {
        let events: Vec<Event> = self.reads().each(
            "SELECT body FROM events
             WHERE thread = ?1 AND body ->> '$.kind' = 'step'
             AND seq > coalesce((
                 SELECT max(seq) FROM events
                 WHERE thread = ?1 AND body ->> '$.kind' = 'turn_started'
             ), 0)
             ORDER BY seq",
            [thread.to_string()],
            |row| json(row, 0),
        )?;
        let mut running: Vec<event::Step> = vec![];
        for event in events {
            let EventKind::Step(step) = event.kind else {
                continue;
            };
            running.retain(|known| known.id != step.id);
            if step.status == StepStatus::Running {
                running.push(step);
            }
        }
        Ok(running.into_iter().map(|step| step.subject).collect())
    }

    pub fn asks(&self, thread: ThreadId) -> Result<Option<Asks>> {
        match self.summary(thread)? {
            Some(summary) => subthread_summary::what_it_asks(&self.db, thread, &summary),
            None => Ok(None),
        }
    }

    pub fn summary(&self, thread: ThreadId) -> Result<Option<Summary>> {
        read_summary(&self.db, thread)
    }

    pub fn move_threads(&self, from: ProjectId, to: ThreadTarget) -> Result<()> {
        let [project, space, chat] = target_columns::write(to);
        self.db.execute(
            "UPDATE threads SET project = ?2, space = ?3, chat = ?4 WHERE project = ?1",
            params![from.to_string(), project, space, chat],
        )?;
        Ok(())
    }

    pub fn repo_moved(&self, from: &Path, to: &Path) -> Result<()> {
        self.db.execute(
            "UPDATE threads SET local = json_set(local, '$.repo', ?2)
             WHERE iif(json_valid(local), local ->> '$.repo' = ?1, 0)",
            params![from.to_string_lossy(), to.to_string_lossy()],
        )?;
        Ok(())
    }

    pub fn target(&self, thread: ThreadId) -> Result<ThreadTarget> {
        read_target(&self.db, thread)
    }

    pub fn setting<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let row = |row: &rusqlite::Row<'_>| row.get::<_, String>(0);
        let value = self
            .db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], row)
            .optional()?;
        Ok(value
            .map(|value| serde_json::from_str(&value))
            .transpose()?
            .unwrap_or_default())
    }

    pub fn advanced(&self) -> Result<SystemLimits> {
        self.setting(ADVANCED)
    }

    pub fn set_advanced(&self, advanced: &SystemLimits) -> Result<()> {
        self.set_setting(ADVANCED, advanced)
    }

    pub fn set_setting(&self, key: &str, value: &impl serde::Serialize) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [key, &serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn local(&self, thread: ThreadId) -> Result<Local> {
        read_local(&self.db, thread)
    }

    pub fn whole(&self, thread: ThreadId, content: &mut [Block]) -> Result<()> {
        inline_blobs(content, |id| {
            let file = self.blob(id, thread)?;
            Ok(file.map(|(_, bytes)| bytes))
        })
    }

    pub fn previews(&self) -> Previews {
        let path = self.db.path().filter(|path| !path.is_empty());
        path.map_or_else(Previews::in_memory, |path| {
            Previews::beside(Path::new(path))
        })
    }

    pub fn has_blob(&self, id: BlobId, thread: ThreadId) -> Result<bool> {
        let is_here = "SELECT EXISTS (SELECT 1 FROM blobs WHERE id = ?1 AND thread = ?2)";
        let its = [id.to_string(), thread.to_string()];
        if self.db.query_row(is_here, its, |row| row.get(0))? {
            return Ok(true);
        }
        if !exists(&self.db, thread)? {
            return Ok(false);
        }
        self.output.has_file(id, thread).map_err(StoreError::Output)
    }

    pub fn blob(&self, id: BlobId, thread: ThreadId) -> Result<Option<(String, Vec<u8>)>> {
        let not_moved = self
            .db
            .query_row(
                "SELECT mime, bytes FROM blobs WHERE id = ?1 AND thread = ?2",
                [id.to_string(), thread.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if not_moved.is_some() || !exists(&self.db, thread)? {
            return Ok(not_moved);
        }
        self.output.file(id, thread).map_err(StoreError::Output)
    }

    pub fn delete(&mut self, thread: ThreadId, now_ms: u64) -> Result<Option<Told>> {
        let mut deleted: BTreeSet<ThreadId> = self.setting(DELETED)?;
        deleted.insert(thread);
        deleted.retain(|id| now_ms.saturating_sub(id.created_ms()) < MAY_START_AGAIN_FOR_MS);
        let deleted = serde_json::to_string(&deleted)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let told = inbox::tell_of_deleting(&tx, thread)?;
        let count = tx.execute("DELETE FROM threads WHERE id = ?1", [thread.to_string()])?;
        if count == 0 {
            return Err(StoreError::NoThread);
        }
        tx.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [DELETED, &deleted],
        )?;
        migration::to_forget(&tx, thread)?;
        tx.commit()?;
        let forgotten = self.forget_some_of_deleted();
        log_error("couldn't delete what a thread printed yet", forgotten);
        Ok(told)
    }

    pub fn was_deleted(&self, thread: ThreadId) -> Result<bool> {
        let deleted: BTreeSet<ThreadId> = self.setting(DELETED)?;
        Ok(deleted.contains(&thread))
    }

    pub fn tool_call_answer(
        &self,
        thread: ThreadId,
        id: &str,
    ) -> Result<Option<serde_json::Value>> {
        let mut query = self
            .db
            .prepare_cached("SELECT answer FROM tool_calls WHERE thread = ?1 AND id = ?2")?;
        let answer: Option<String> = query
            .query_row(params![thread.to_string(), id], |row| row.get(0))
            .optional()?;
        answer
            .map(|answer| serde_json::from_str(&answer).map_err(StoreError::from))
            .transpose()
    }

    pub fn step_mcp(
        &self,
        thread: ThreadId,
        step_id: &str,
    ) -> Result<Option<meh_proto::event::StepMcp>> {
        let since = self.reads().last_turn_ended_at(thread)?.cast_signed();
        let mut query = self.db.prepare_cached(
            "SELECT body ->> '$.mcp' FROM events
             WHERE thread = ?1
               AND seq > ?3
               AND body ->> '$.kind' = 'step'
               AND body ->> '$.id' = ?2
               AND body ->> '$.mcp' IS NOT NULL
             ORDER BY seq DESC
             LIMIT 1",
        )?;
        let raw: Option<String> = query
            .query_row(params![thread.to_string(), step_id, since], |row| {
                row.get(0)
            })
            .optional()?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let mcp: meh_proto::event::StepMcp = serde_json::from_str(&raw)?;
        let is_verified = matches!(
            mcp.source,
            meh_proto::event::StepMcpSource::Service { .. }
                | meh_proto::event::StepMcpSource::Extension { .. }
        );
        Ok(is_verified.then_some(mcp))
    }

    pub fn widget_steps(
        &self,
        thread: ThreadId,
        first: u64,
        last: u64,
        tools: &BTreeMap<String, Vec<String>>,
        limit: usize,
    ) -> Result<meh_link::api::gateway_rpc::WidgetStepsReply> {
        if tools.is_empty() || limit == 0 || first > last {
            return Ok(meh_link::api::gateway_rpc::WidgetStepsReply {
                events: vec![],
                complete: true,
            });
        }
        let mut complete = true;
        let matching_seqs = {
            let mut query = self.db.prepare_cached(
                "SELECT seq, body ->> '$.mcp' FROM events
                 WHERE thread = ?1
                   AND seq BETWEEN ?2 AND ?3
                   AND body ->> '$.kind' = 'step'
                   AND body ->> '$.status' <> 'running'
                   AND body ->> '$.mcp' IS NOT NULL
                 ORDER BY seq DESC",
            )?;
            let mut rows = query.query(params![
                thread.to_string(),
                first.cast_signed(),
                last.cast_signed(),
            ])?;
            let mut seqs = Vec::new();
            while let Some(row) = rows.next()? {
                let seq = row.get::<_, i64>(0)?.cast_unsigned();
                let raw: String = row.get(1)?;
                let Ok(mcp) = serde_json::from_str::<meh_proto::event::StepMcp>(&raw) else {
                    continue;
                };
                let extension = match &mcp.source {
                    meh_proto::event::StepMcpSource::Service { extension, .. }
                    | meh_proto::event::StepMcpSource::Extension { extension, .. } => {
                        extension.as_str()
                    }
                    _ => continue,
                };
                if tools
                    .get(extension)
                    .is_some_and(|allowed| allowed.iter().any(|name| name == &mcp.tool))
                {
                    if seqs.len() >= limit {
                        complete = false;
                        break;
                    }
                    seqs.push(seq);
                }
            }
            seqs
        };
        let mut events = Vec::with_capacity(matching_seqs.len());
        let mut bytes = 0usize;
        for seq in matching_seqs {
            if let Some(event) = self.opened(thread, seq.saturating_sub(1))?
                && event.seq == seq
                && matches!(
                    &event.kind,
                    EventKind::Step(step) if !step.brief.is_some_and(|brief| brief.is_gone)
                )
            {
                let size = serde_json::to_string(&event)?.len();
                if size > WHOLE_AT_ONCE {
                    complete = false;
                    continue;
                }
                if bytes + size > WHOLE_AT_ONCE {
                    complete = false;
                    break;
                }
                bytes += size;
                events.push(event);
            }
        }
        events.reverse();
        Ok(meh_link::api::gateway_rpc::WidgetStepsReply { events, complete })
    }

    pub fn delete_tool_call(&self, thread: ThreadId, id: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM tool_calls WHERE thread = ?1 AND id = ?2",
            params![thread.to_string(), id],
        )?;
        Ok(())
    }

    pub fn keep_only_tool_calls(&mut self, keep: &BTreeSet<(ThreadId, String)>) -> Result<()> {
        self.db.execute(
            "DELETE FROM tool_calls WHERE (thread, id) NOT IN (
                 SELECT value ->> 0, value ->> 1 FROM json_each(?1)
             )",
            [serde_json::to_string(keep)?],
        )?;
        Ok(())
    }
}

fn write(
    db: &Connection,
    output: &Output,
    thread: ThreadId,
    at_ms: u64,
    change: &Change,
) -> Result<Written> {
    let mut summary = read_summary(db, thread)?.ok_or(StoreError::NoThread)?;
    let before = summary.clone();
    summary.note_what_shows();
    let mut change = change.clone();
    let mut events = vec![];
    for kind in &change.events {
        events.push(add(
            db,
            output,
            thread,
            &mut summary,
            at_ms,
            kind.clone(),
            &change,
        )?);
    }
    let local = change.local.as_ref();
    let local = local.map(|local| write_local(db, thread, local));
    let mut local = local.transpose()?;
    let lines: Vec<_> = events.iter().map(|event| event.seq).collect();
    for item in &change.items {
        inbox::change(db, thread, item, &lines)?;
    }
    for its in &change.pull_requests {
        pull_requests::know(db, thread, its)?;
    }
    for call in &change.tool_calls {
        let answer = serde_json::to_string(&call.answer)?;
        db.execute(
            "INSERT OR REPLACE INTO tool_calls (thread, id, answer, at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![thread.to_string(), call.id, answer, at_ms.cast_signed()],
        )?;
    }
    inbox::note_whats_coming(db, thread, &mut summary, at_ms)?;
    if inbox::wont_go_on(&summary) {
        let usage = match local.as_mut() {
            Some(local) => {
                let (choice, usage) = local.accounting.finish_forced();
                if let Some(choice) = choice {
                    change.turn_choice = Some(choice);
                }
                if usage != UsageTotals::default() {
                    local.counted.add(&usage);
                }
                usage
            }
            None => UsageTotals::default(),
        };
        let stopped = EventKind::turn_finished(TurnEnd::Interrupted, usage);
        events.push(add(
            db,
            output,
            thread,
            &mut summary,
            at_ms,
            stopped,
            &change,
        )?);
        if let Some(local) = local.as_mut() {
            *local = write_local(db, thread, local)?;
        }
    }
    let told = inbox::tell_the_parent(db, thread, &summary, &change.events)?;
    if summary != before {
        write_summary(db, thread, &summary)?;
    }
    Ok(Written {
        events,
        summary,
        local,
        told,
        handed: inbox::handed(db, thread)?,
    })
}

fn add(
    db: &Connection,
    output: &Output,
    thread: ThreadId,
    summary: &mut Summary,
    at_ms: u64,
    kind: EventKind,
    change: &Change,
) -> Result<Event> {
    let mut event = Event {
        seq: summary.seq + 1,
        at_ms,
        kind,
    };
    let under_way = summary.pace.turn.clone();
    let is_counted = !summary.as_stored().goes_on;
    summary.apply(&event)?;
    let files = extract_event_blobs(&mut event);
    if let EventKind::Answered { id, .. } = &event.kind
        && change.form_answers.contains(id)
    {
        let mut body = serde_json::to_value(&event)?;
        body["elicitation"] = true.into();
        insert_body(db, thread, event.seq, &body.to_string())?;
    } else {
        put(db, output, thread, &event, &files)?;
    }
    search::note(db, thread, &event)?;
    turns::note(db, thread, &event)?;
    artifacts::record_event(db, thread, &event)?;
    if is_counted && matches!(event.kind, EventKind::TurnFinished { .. }) {
        let choice = change.turn_choice.as_ref().unwrap_or(&summary.choice);
        ledger::note(
            db,
            thread,
            summary,
            choice,
            under_way,
            &event,
            change.says_when_blocked,
        )?;
    }
    inbox::follow(db, thread, &event)?;
    Ok(event)
}

fn keep_whats_big_apart(tx: &Transaction) -> std::result::Result<(), Failure> {
    let big = "SELECT thread, seq FROM events WHERE length(body) > ?1";
    extract_blobs_from_rows(tx, big)?;
    tx.execute("DELETE FROM settings WHERE key = 'lifted'", [])?;
    Ok(())
}

fn keep_what_apps_were_given_apart(tx: &Transaction) -> std::result::Result<(), Failure> {
    let big = "SELECT thread, seq FROM events
               WHERE length(body) > ?1 AND body ->> '$.kind' = 'shown'";
    extract_blobs_from_rows(tx, big)?;
    turns::rebuild_outlines(tx)
}

fn extract_blobs_from_rows(tx: &Transaction, which: &str) -> std::result::Result<(), Failure> {
    let big = {
        let mut query = tx.prepare(which)?;
        let rows = query.query_map([INLINE_LIMIT as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (thread, seq) in big {
        let body: String = tx.query_row(
            "SELECT body FROM events WHERE thread = ?1 AND seq = ?2",
            params![thread, seq],
            |row| row.get(0),
        )?;
        let (Ok(mut event), Ok(id)) = (serde_json::from_str::<Event>(&body), thread.parse()) else {
            continue;
        };
        let files = extract_event_blobs(&mut event);
        keep_here(tx, id, &files)?;
        tx.execute(
            "UPDATE events SET body = ?3 WHERE thread = ?1 AND seq = ?2",
            params![thread, seq, serde_json::to_string(&event)?],
        )?;
    }
    Ok(())
}

fn is_for_an_agent(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::UserMessage { .. } | EventKind::MessageEdited { .. }
    )
}

fn has_files_apart(kind: &EventKind) -> bool {
    if is_for_an_agent(kind) {
        return false;
    }
    let mut kind = kind.clone();
    let content = kind.content_mut();
    content.iter_mut().for_each(Block::gives_apart);
    let mut files = content.iter_mut().flat_map(Block::data_mut);
    files.any(|(_, data)| exceeds_inline_limit(data))
}

fn extract_event_blobs(event: &mut Event) -> Vec<ExtractedBlob> {
    extract(event.kind.content_mut(), event.at_ms)
}

fn keep_here(db: &Connection, thread: ThreadId, files: &[ExtractedBlob]) -> Result<()> {
    for ExtractedBlob { id, mime, bytes } in files {
        db.execute(
            "INSERT INTO blobs (id, thread, mime, bytes) VALUES (?1, ?2, ?3, ?4)",
            params![id.to_string(), thread.to_string(), mime, bytes],
        )?;
    }
    Ok(())
}

fn put(
    db: &Connection,
    output: &Output,
    thread: ThreadId,
    event: &Event,
    files: &[ExtractedBlob],
) -> Result<()> {
    let apart = Printed::apart(event);
    if apart.is_none() && files.is_empty() {
        return insert_event(db, thread, event);
    }
    if is_for_an_agent(&event.kind) {
        keep_here(db, thread, files)?;
        return insert_event(db, thread, event);
    }
    let printed = apart.as_ref().map(|(_, printed)| printed);
    if !output.keeps(thread, event.seq, printed, files) {
        if output.takes_new() {
            migration::starts_again(db)?;
        }
        keep_here(db, thread, files)?;
        return insert_event(db, thread, event);
    }
    let Some((short, _)) = apart else {
        return insert_event(db, thread, event);
    };
    let mut body = serde_json::to_value(short)?;
    body[APART] = true.into();
    insert_body(db, thread, event.seq, &body.to_string())
}

fn insert_event(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    insert_body(db, thread, event.seq, &serde_json::to_string(event)?)
}

fn insert_body(db: &Connection, thread: ThreadId, seq: u64, body: &str) -> Result<()> {
    db.prepare_cached("INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)")?
        .execute(params![thread.to_string(), seq as i64, body])?;
    Ok(())
}

fn exists(db: &Connection, thread: ThreadId) -> Result<bool> {
    let mut query = db.prepare_cached("SELECT EXISTS (SELECT 1 FROM threads WHERE id = ?1)")?;
    Ok(query.query_row([thread.to_string()], |row| row.get(0))?)
}

fn read_target(db: &Connection, thread: ThreadId) -> Result<ThreadTarget> {
    let mut query = db.prepare_cached("SELECT project, space, chat FROM threads WHERE id = ?1")?;
    let read = |row: &rusqlite::Row<'_>| target_columns::read(row, 0);
    let target = query.query_row([thread.to_string()], read).optional()?;
    target.flatten().ok_or(StoreError::NoThread)
}

fn read_summary(db: &Connection, thread: ThreadId) -> Result<Option<Summary>> {
    let body: Option<String> = db
        .prepare_cached("SELECT summary FROM threads WHERE id = ?1")?
        .query_row([thread.to_string()], |row| row.get(0))
        .optional()?;
    Ok(body.map(|body| serde_json::from_str(&body)).transpose()?)
}

fn write_summary(db: &Connection, thread: ThreadId, summary: &Summary) -> Result<()> {
    db.prepare_cached("UPDATE threads SET summary = ?2 WHERE id = ?1")?
        .execute(params![thread.to_string(), serde_json::to_string(summary)?])?;
    Ok(())
}

fn read_local(db: &Connection, thread: ThreadId) -> Result<Local> {
    let body: Option<String> = db
        .prepare_cached("SELECT local FROM threads WHERE id = ?1")?
        .query_row([thread.to_string()], |row| row.get(0))
        .optional()?;
    Ok(serde_json::from_str(&body.ok_or(StoreError::NoThread)?)?)
}

fn write_local(db: &Connection, thread: ThreadId, local: &Local) -> Result<Local> {
    let local = Local {
        repo: read_local(db, thread)?.repo,
        ..ports::with_its_port(db, thread, local)?
    };
    db.prepare_cached("UPDATE threads SET local = ?2 WHERE id = ?1")?
        .execute(params![thread.to_string(), serde_json::to_string(&local)?])?;
    sessions::note(db, thread, &local)?;
    Ok(local)
}

fn last_message(db: &Connection, thread: ThreadId) -> Result<Option<String>> {
    let mut query = db.prepare_cached(
        "SELECT body FROM events
         WHERE thread = ?1 AND body ->> '$.kind' IN ('agent_message', 'replied')
         ORDER BY seq DESC LIMIT 1",
    )?;
    said(&mut query, thread)
}

fn last_of(db: &Connection, thread: ThreadId, kind: &str) -> Result<Option<Event>> {
    let mut query = db.prepare_cached(
        "SELECT body FROM events WHERE thread = ?1 AND body ->> '$.kind' = ?2
         ORDER BY seq DESC LIMIT 1",
    )?;
    let body: Option<String> = query
        .query_row([thread.to_string().as_str(), kind], |row| row.get(0))
        .optional()?;
    Ok(body.map(|body| serde_json::from_str(&body)).transpose()?)
}

fn said(query: &mut rusqlite::CachedStatement, thread: ThreadId) -> Result<Option<String>> {
    let body = query
        .query_row([thread.to_string()], |row| row.get::<_, String>(0))
        .optional()?;
    let Some(body) = body else { return Ok(None) };
    let event: Event = serde_json::from_str(&body)?;
    let (EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. }) = event.kind
    else {
        return Ok(None);
    };
    Ok(Some(texts(&content).collect::<Vec<_>>().join("\n")))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::habitat::{SandboxInstance, sandbox::layout::SandboxLayout};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use meh_daemon_common::target_columns::table_checks::{has_no_check, without_new_columns};
    use meh_proto::{
        content::Looks,
        event::Usage,
        id::{MessageId, ProfileId, QuestionId, SpaceId},
        thread::Mark,
    };

    pub fn created() -> EventKind {
        meh_testing::created_event("New thread", ProfileId::made_at(1))
    }

    fn adds_missing_targets(db: &Connection) {
        for target in ["space", "chat"] {
            let knows = "SELECT count(*) FROM pragma_table_xinfo('threads') WHERE name = ?1";
            let knows: bool = db.query_row(knows, [target], |row| row.get(0)).unwrap();
            if !knows {
                let add = format!("ALTER TABLE threads ADD COLUMN {target} TEXT");
                db.execute(&add, []).unwrap();
            }
        }
    }

    pub fn with_thread(store: &mut Store) -> (ThreadId, ProjectId) {
        adds_missing_targets(&store.db);
        let (thread, project) = (ThreadId::made_at(1), ProjectId::made_at(1));
        let mut worktree = Worktree::at("/w".into());
        (worktree.branch, worktree.base) = ("meh/x".into(), "0".into());
        let local = Local {
            repo: "/r".into(),
            worktree,
            ..Local::default()
        };
        store
            .create(thread, project, 1, vec![created()], &local)
            .unwrap();
        let port = store.local(thread).unwrap().port;
        assert_eq!(store.local(thread).unwrap(), Local { port, ..local });
        (thread, project)
    }

    pub fn made_in(store: &mut Store, thread: ThreadId, target: ThreadTarget) {
        store
            .create(thread, target, 1, vec![created()], &Local::default())
            .unwrap();
    }

    pub fn made_by_an_older_mehd(path: &Path, version: usize) -> Connection {
        let mut db = Connection::open(path).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        migrate(&mut db, None, &STEPS[..version]).unwrap();
        db
    }

    pub fn with_old_thread(store: &Store) -> ThreadId {
        adds_missing_targets(&store.db);
        let thread = ThreadId::made_at(1);
        let created = Event {
            seq: 1,
            at_ms: 1,
            kind: created(),
        };
        let summary = serde_json::to_string(&Summary::start(&created).unwrap()).unwrap();
        let add = "INSERT INTO threads (id, project, summary, local) VALUES (?1, ?2, ?3, '{}')";
        let project = ProjectId::made_at(1).to_string();
        let its = [thread.to_string(), project, summary];
        store.db.execute(add, its).unwrap();
        insert_event(&store.db, thread, &created).unwrap();
        thread
    }

    fn seqs(events: &[Event]) -> Vec<u64> {
        events.iter().map(|e| e.seq).collect()
    }

    #[test]
    fn a_mehd_that_wrote_down_calls_forgets_them_and_keeps_what_connectors_can_do() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("threads.db");
        for (at, (before, after)) in [
            (
                r#"{"learned":{"a":1},"calls":{"c":{"9":7}}}"#,
                r#"{"learned":{"a":1}}"#,
            ),
            (r#"{"calls":{"c":3}}"#, "{}"),
            ("{", "{"),
        ]
        .into_iter()
        .enumerate()
        {
            let path = path.with_extension(at.to_string());
            let mut old = made_by_an_older_mehd(&path, 15);
            let put = "INSERT INTO settings (key, value) VALUES ('connectors', ?1)";
            old.execute(put, [before]).unwrap();
            migrate(&mut old, None, &STEPS[..30]).unwrap();
            let day = "INSERT INTO connector_days VALUES ('d', 9, 3)";
            old.execute(day, []).unwrap();
            drop(old);
            let store = Store::open(&path).unwrap();
            let one = |sql: &str| store.db.query_row(sql, [], |row| row.get::<_, String>(0));
            let kept = "SELECT value FROM settings WHERE key = 'connectors'";
            assert_eq!(one(kept).unwrap(), after);
            let left = "SELECT name FROM sqlite_schema WHERE sql LIKE '%connector_calls%'
                            OR sql LIKE '%connector_days%'";
            one(left).unwrap_err();
        }
    }

    #[test]
    fn a_thread_from_before_sandboxes_lives_on_the_host_and_an_older_mehd_stays_out() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("threads.db");
        let mut store = Store::of(made_by_an_older_mehd(&path, 23), None);
        let (thread, _) = with_thread(&mut store);
        let forgets = "UPDATE threads SET local = json_remove(local, '$.lives_in')";
        assert_eq!(store.db.execute(forgets, []).unwrap(), 1);
        drop(store);

        let mut store = Store::open(&path).unwrap();
        let mut local = store.local(thread).unwrap();
        assert_eq!(local.lives_in, HabitatLocation::Host);
        assert_eq!(local.repo, PathBuf::from("/r"));
        let instance = SandboxInstance {
            layout: SandboxLayout::for_thread(&folder.join("sandboxes"), thread),
            store: folder.join("stores/acme/api.git"),
            repository: "acme/api".to_owned(),
        };
        local.lives_in = HabitatLocation::Sandbox(instance);
        let change = Change {
            local: Some(local.clone()),
            ..Change::default()
        };
        store.commit(thread, 2, &change).unwrap();
        assert_eq!(store.local(thread).unwrap(), local);
        drop(store);

        let mut db = Connection::open(&path).unwrap();
        assert!(migrate(&mut db, None, &STEPS[..23]).is_err());
    }

    #[test]
    fn what_an_agent_just_heard_before_an_update_is_still_in_doubt_after_it() {
        let folder = meh_testing::TestDir::new();
        for (at, (before, after)) in [(r#""h-1""#, vec!["h-1".to_owned()]), ("null", vec![])]
            .into_iter()
            .enumerate()
        {
            let path = folder.join(format!("threads-{at}.db"));
            let mut store = Store::of(made_by_an_older_mehd(&path, 41), None);
            let (thread, _) = with_thread(&mut store);
            let had = "UPDATE threads SET local = json_set(local, '$.just_heard', json(?1))";
            assert_eq!(store.db.execute(had, [before]).unwrap(), 1);
            drop(store);
            let store = Store::open(&path).unwrap();
            assert_eq!(store.local(thread).unwrap().just_heard, after);
        }
        let mut store = Store::of(made_by_an_older_mehd(&folder.join("none.db"), 41), None);
        let (thread, _) = with_thread(&mut store);
        let forgets = "UPDATE threads SET local = json_remove(local, '$.just_heard')";
        assert_eq!(store.db.execute(forgets, []).unwrap(), 1);
        let store = Store::prepare(store.db, None).unwrap();
        assert!(store.local(thread).unwrap().just_heard.is_empty());
    }

    #[test]
    fn threads_from_before_spaces_stay_as_they_were_and_one_can_be_in_a_space() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("threads.db");
        let old = made_by_an_older_mehd(&path, 55);
        let (first, project) = (ThreadId::made_at(1), ProjectId::made_at(1));
        let first_event = Event {
            seq: 1,
            at_ms: 1,
            kind: created(),
        };
        let summary = serde_json::to_string(&Summary::start(&first_event).unwrap()).unwrap();
        let put = "INSERT INTO threads (id, project, summary, local) VALUES (?1, ?2, ?3, '{}')";
        let its = [first.to_string(), project.to_string(), summary];
        old.execute(put, its).unwrap();
        insert_event(&old, first, &first_event).unwrap();
        let put = "INSERT INTO threads (id, project, summary, local, owes_news, kept_ms)
             VALUES (?1, 'p', ?2, ?3, 1, 7)";
        let summary = format!(
            r#"{{"parent": "{first}", "archived_at_ms": 5, "expired_at_ms": 6,
                "pr": {{"number": 7}}, "earlier_prs": [{{"number": 3}}]}}"#
        );
        let local = r#"{"is_chat": true, "removed": true, "forgotten": true, "port": 20001,
            "lives_in": {"folder": {}}}"#;
        for (at, summary, local) in [
            (2, summary.as_str(), local),
            (3, "not json", "{"),
            (4, "{}", r#"{"is_chat": false}"#),
            (5, "{}", r#"{"is_chat": null}"#),
        ] {
            let id = ThreadId::made_at(at).to_string();
            old.execute(put, [&id, summary, local]).unwrap();
        }
        old.execute("DROP INDEX threads_of_chats", []).unwrap();
        let before = without_new_columns(&old, "threads");
        let events = without_new_columns(&old, "events");
        drop(old);

        let mut db = Connection::open(&path).unwrap();
        migrate(&mut db, None, &STEPS[..56]).unwrap();
        let targets = "SELECT group_concat(coalesce(project, '') || '|' || coalesce(chat, ''), ' ')
             FROM (SELECT * FROM threads WHERE 'p' IN (project, chat) ORDER BY id)";
        let targets: String = db.query_row(targets, [], |row| row.get(0)).unwrap();
        assert_eq!(targets, "|p p| p| p|", "only one that says so is a chat");
        db.execute_batch(
            "DROP INDEX threads_of_chats;
             UPDATE threads SET project = chat, chat = NULL WHERE chat IS NOT NULL;",
        )
        .unwrap();
        assert_eq!(without_new_columns(&db, "threads"), before);
        assert_eq!(without_new_columns(&db, "events"), events);
        has_no_check(&db, "threads");
        db.execute("DELETE FROM threads WHERE project = 'p'", [])
            .unwrap();
        drop(db);

        let mut store = Store::open(&path).unwrap();
        let (its, space) = (ThreadId::made_at(6), SpaceId::made_at(1));
        store
            .create(its, space, 1, vec![created()], &Local::default())
            .unwrap();
        assert_eq!(store.target(first).unwrap(), project.into());
        assert_eq!(store.target(its).unwrap(), space.into());
        let all = store.reads().all().unwrap().into_iter();
        let all: Vec<_> = all.map(|(id, (target, _))| (id, target)).collect();
        assert_eq!(all, [(first, project.into()), (its, space.into())]);
        assert!(store.reads().projects().unwrap().into_iter().eq([project]));
    }

    #[test]
    fn a_thread_in_a_folder_keeps_an_older_mehd_out() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("threads.db");
        let mut store = Store::of(made_by_an_older_mehd(&path, 29), None);
        let (thread, _) = with_thread(&mut store);
        drop(store);

        let mut store = Store::open(&path).unwrap();
        let mut local = store.local(thread).unwrap();
        assert_eq!(local.lives_in, HabitatLocation::Host);
        local.lives_in = HabitatLocation::Folder;
        let change = Change {
            local: Some(local.clone()),
            ..Change::default()
        };
        store.commit(thread, 2, &change).unwrap();
        assert_eq!(store.local(thread).unwrap(), local);
        drop(store);

        let mut db = Connection::open(&path).unwrap();
        assert!(migrate(&mut db, None, &STEPS[..29]).is_err());
    }

    #[test]
    fn an_app_that_was_away_gets_exactly_what_it_missed() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        for n in 0..5 {
            store
                .append(thread, n, EventKind::note(n.to_string()))
                .unwrap();
        }
        assert_eq!(
            seqs(&store.reads().after(thread, 0, 100).unwrap()),
            [1, 2, 3, 4, 5, 6]
        );
        assert_eq!(seqs(&store.reads().after(thread, 4, 100).unwrap()), [5, 6]);
        assert_eq!(
            seqs(&store.reads().after(thread, 0, 2).unwrap()),
            [1, 2],
            "a page at a time"
        );
        assert!(store.reads().after(thread, 6, 100).unwrap().is_empty());
        assert!(matches!(
            store.reads().after(ThreadId::made_at(2), 0, 1),
            Err(StoreError::NoThread)
        ));
    }

    #[test]
    fn a_forced_end_settles_usage_observed_before_it() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        store.append(thread, 2, EventKind::TurnStarted).unwrap();
        let response = meh_proto::event::Response {
            model: Some("big".into()),
            usage: Some(Usage {
                output: 3,
                ..Usage::default()
            }),
            ..Default::default()
        };
        let mut local = store.local(thread).unwrap();
        local.accounting.begin(meh_proto::event::ModelChoice {
            model: "m".into(),
            effort: None,
        });
        local.accounting.observe(&response);
        let change = Change {
            events: vec![EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage: UsageTotals::default(),
                nothing_for_you: false,
                goes_on: true,
            }],
            local: Some(local),
            ..Change::default()
        };
        let written = store.commit(thread, 5, &change).unwrap();
        let forced = written
            .events
            .iter()
            .filter_map(|event| match &event.kind {
                EventKind::TurnFinished {
                    end: TurnEnd::Interrupted,
                    usage,
                    ..
                } => Some(usage.clone()),
                _ => None,
            })
            .next_back()
            .expect("a forced end");
        assert_eq!(forced.all.output, 3);
        let local = written.local.unwrap();
        assert_eq!(local.accounting, TurnAccounting::default());
        assert_eq!(local.counted.all.output, 3);
    }

    #[test]
    fn a_rejected_event_leaves_nothing_behind() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        assert!(store.append(thread, 2, created()).is_err());
        assert_eq!(
            store
                .append(thread, 3, EventKind::TurnStarted)
                .unwrap()
                .0
                .seq,
            2
        );
    }

    #[test]
    fn a_reader_sees_each_change_and_can_make_none() {
        let dir = meh_testing::TestDir::new();
        let mut store = Store::open(&dir.join("threads.db")).unwrap();
        let reader = store.reader().unwrap().unwrap();
        let (thread, _) = with_thread(&mut store);
        store.append(thread, 2, EventKind::note("x")).unwrap();
        assert_eq!(seqs(&reader.reads().after(thread, 0, 9).unwrap()), [1, 2]);
        let write = reader.reads().db.execute("DELETE FROM events", []);
        assert!(write.is_err());
        assert!(Store::in_memory().unwrap().reader().unwrap().is_none());
    }

    #[test]
    fn numbering_and_state_continue_after_a_restart() {
        let dir = meh_testing::TestDir::new();
        let path = dir.join("threads.db");
        let mut store = Store::open(&path).unwrap();
        let (thread, _) = with_thread(&mut store);
        store.append(thread, 2, EventKind::TurnStarted).unwrap();
        drop(store);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(
            store.reads().all().unwrap()[&thread].1.mark(),
            Mark::Running
        );
        let end = EventKind::turn_finished(TurnEnd::Interrupted, Usage::default());
        let (event, summary) = store.append(thread, 3, end).unwrap();
        assert_eq!((event.seq, summary.mark()), (3, Mark::Idle));
    }

    #[test]
    fn two_connections_never_share_a_number() {
        let dir = meh_testing::TestDir::new();
        let path = dir.join("threads.db");
        let mut first = Store::open(&path).unwrap();
        let mut second = Store::open(&path).unwrap();
        let (thread, _) = with_thread(&mut first);
        let note = || EventKind::note("x");

        first.db.execute_batch("BEGIN IMMEDIATE").unwrap();
        let gets_ahead = move |_| {
            first.db.execute_batch("ROLLBACK").unwrap();
            first.append(thread, 2, note()).unwrap().0.seq == 2
        };
        second.db.busy_handler(Some(gets_ahead)).unwrap();
        let (event, summary) = second.append(thread, 3, note()).unwrap();
        assert_eq!((event.seq, summary.seq), (3, 3));
        assert_eq!(
            seqs(&second.reads().after(thread, 0, 10).unwrap()),
            [1, 2, 3]
        );
    }

    fn seen(picture: &[u8]) -> EventKind {
        EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![
                Block::Image {
                    mime: "image/png".into(),
                    data: Data::Base64(STANDARD.encode(picture)),
                    name: None,
                    looks: Looks::default(),
                },
                Block::text("x".repeat(20_000)),
            ],
            device: None,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        }
    }

    fn content(event: &Event) -> &[Block] {
        match &event.kind {
            EventKind::UserMessage { content, .. } => content,
            kind => panic!("{kind:?}"),
        }
    }

    fn extracted_blob_id(event: &Event) -> BlobId {
        match &content(event)[0] {
            Block::Image {
                data: Data::Blob { id, .. },
                ..
            } => *id,
            block => panic!("{block:?}"),
        }
    }

    #[test]
    fn whats_big_is_kept_apart_and_an_agent_still_gets_it_whole() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let big = [7; 20_000];
        let (event, _) = store.append(thread, 2, seen(&big)).unwrap();
        let blob = store.blob(extracted_blob_id(&event), thread).unwrap();
        assert_eq!(blob, Some(("image/png".into(), big.to_vec())));
        assert_eq!(
            store.reads().after(thread, 1, 10).unwrap(),
            std::slice::from_ref(&event)
        );

        let EventKind::UserMessage { content: sent, .. } = seen(&big) else {
            unreachable!()
        };
        let mut back = content(&event).to_vec();
        store.whole(thread, &mut back).unwrap();
        assert_eq!(back, sent);

        let small = seen(b"small");
        let (event, _) = store.append(thread, 3, small.clone()).unwrap();
        assert_eq!(event.kind, small, "small ones travel along");
    }

    #[test]
    fn step_mcp_is_only_looked_up_in_the_current_turn() {
        use meh_proto::event::{StepKind, StepMcp, StepMcpSource};

        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let mcp = StepMcp {
            source: StepMcpSource::Service {
                extension: "sentry".into(),
                installation: "inst-1".into(),
            },
            tool: "get_issue_details".into(),
            input: None,
        };
        let step = EventKind::Step(event::Step {
            id: "mcp-1".into(),
            kind: StepKind::Other,
            subject: "get_issue_details".into(),
            status: StepStatus::Running,
            files: vec![],
            result: vec![],
            helper: None,
            tool: None,
            brief: None,
            about: None,
            mcp: Some(Box::new(mcp.clone())),
        });
        store.append(thread, 2, EventKind::TurnStarted).unwrap();
        store.append(thread, 3, step).unwrap();
        assert_eq!(store.step_mcp(thread, "mcp-1").unwrap(), Some(mcp));
        assert_eq!(store.step_mcp(thread, "mcp-2").unwrap(), None);

        let over = EventKind::turn_finished(TurnEnd::Finished, UsageTotals::default());
        store.append(thread, 4, over).unwrap();
        store.append(thread, 5, EventKind::TurnStarted).unwrap();
        assert_eq!(store.step_mcp(thread, "mcp-1").unwrap(), None);
    }

    #[test]
    fn last_message_is_the_latest_of_what_it_said_or_replied() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let mut at = 1;
        let mut log = |kind| {
            at += 1;
            store.append(thread, at, kind).unwrap();
            store.last_message(thread).unwrap()
        };
        let id = MessageId::made_at(1);
        let say = |text: &str| EventKind::AgentMessage {
            id,
            content: vec![Block::text(text)],
        };
        let content = vec![Block::text("It's fixed.")];
        log(EventKind::TurnStarted);
        assert_eq!(log(say("Looking")).unwrap(), "Looking");
        let reply = EventKind::Replied { id, content };
        assert_eq!(log(reply).unwrap(), "It's fixed.");
        assert_eq!(log(say("Done.")).unwrap(), "Done.");
        log(EventKind::TurnStarted);
        assert_eq!(
            log(EventKind::Replied {
                id,
                content: vec![Block::text("Draft.")]
            })
            .unwrap(),
            "Draft."
        );
    }

    #[test]
    fn this_turn_is_what_came_since_the_last_one_ended() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let said = EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text("Hi")],
        };
        let end = EventKind::turn_finished(TurnEnd::Finished, Usage::default());
        for kind in [EventKind::TurnStarted, said, end] {
            store.append(thread, 2, kind).unwrap();
        }
        assert_eq!(store.this_turn(thread).unwrap(), []);
        let (began, _) = store.append(thread, 3, EventKind::TurnStarted).unwrap();
        assert_eq!(store.this_turn(thread).unwrap(), [began]);
        assert_eq!(store.last_message(thread).unwrap().unwrap(), "Hi");
    }

    #[test]
    fn text_comes_back_as_text() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let log = |data| Block::Resource {
            uri: "file:///log".into(),
            mime: "application/x-log".into(),
            data,
            looks: Looks::default(),
            card: None,
        };
        let sent = vec![log(Data::Text("a line\n".repeat(4000)))];
        let shown = EventKind::Shown {
            content: sent.clone(),
            by: "show".into(),
            title: None,
        };
        let (event, _) = store.append(thread, 2, shown).unwrap();
        let EventKind::Shown { mut content, .. } = event.kind else {
            unreachable!()
        };
        assert!(serde_json::to_string(&content).unwrap().len() < 300);
        store.whole(thread, &mut content).unwrap();
        assert_eq!(content, sent);
    }

    #[test]
    fn every_file_of_a_card_is_kept_apart_and_comes_back() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let file = |text: &str| meh_proto::content::File {
            mime: "text/csv".into(),
            data: Data::Text(text.repeat(9000)),
            looks: Looks::default(),
        };
        let meh_proto::content::File { mime, data, looks } = file("a,b\n");
        let card = meh_proto::content::Card {
            name: "Rows".into(),
            preview: Some(file("c,d\n")),
            drawn: None,
            original: Some(file("e,f\n")),
        };
        let sent = vec![Block::Resource {
            uri: "a://b".into(),
            mime,
            data,
            looks,
            card: Some(card.into()),
        }];
        let shown = EventKind::Shown {
            content: sent.clone(),
            by: "rows".into(),
            title: None,
        };
        let (event, _) = store.append(thread, 2, shown).unwrap();
        let mut content = event.kind.content().to_vec();
        assert_eq!(
            meh_daemon_common::blob_extraction::blob_ids(&content).len(),
            3
        );
        assert!(serde_json::to_string(&content).unwrap().len() < 900);
        store.whole(thread, &mut content).unwrap();
        assert_eq!(content, sent);
    }

    #[test]
    fn old_threads_get_lighter_too() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("threads.db");
        let mut db = Connection::open(&path).unwrap();
        migrate(&mut db, None, &STEPS[..1]).unwrap();
        let store = Store::of(db, None);
        let thread = with_old_thread(&store);
        let old = Event {
            seq: 2,
            at_ms: 2,
            kind: seen(&[7; 20_000]),
        };
        insert_event(&store.db, thread, &old).unwrap();
        drop(store);

        let store = Store::open(&path).unwrap();
        let event = store.reads().after(thread, 1, 10).unwrap().remove(0);
        assert!(
            store
                .blob(extracted_blob_id(&event), thread)
                .unwrap()
                .is_some()
        );
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.reads().after(thread, 1, 10).unwrap(), [event]);
    }

    #[test]
    fn the_day_it_kept_itself_goes_and_its_settings_stay() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..12]).unwrap();
        let store = Store::of(db, None);
        store.set_setting("load-of-day", &[1]).unwrap();
        store.set_setting("clones-to", &"/a").unwrap();
        let store = Store::prepare(store.db, None).unwrap();
        assert!(store.setting::<Vec<u8>>("load-of-day").unwrap().is_empty());
        assert_eq!(store.setting::<String>("clones-to").unwrap(), "/a");
    }

    #[test]
    fn deleting_takes_events_and_blobs_with_it() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let (event, _) = store.append(thread, 2, seen(&[0; 20_000])).unwrap();
        let blob = extracted_blob_id(&event);
        assert_eq!(
            store.blob(blob, ThreadId::made_at(9)).unwrap(),
            None,
            "another thread's blob"
        );
        assert!(store.blob(blob, thread).unwrap().is_some());
        assert!(!store.was_deleted(thread).unwrap());
        store.delete(thread, thread.created_ms()).unwrap();
        assert_eq!(store.blob(blob, thread).unwrap(), None);
        let again = store.delete(thread, thread.created_ms());
        assert!(matches!(again, Err(StoreError::NoThread)));
        assert!(store.was_deleted(thread).unwrap());
    }

    #[test]
    fn deleted_threads_are_remembered_for_a_week() {
        let mut store = Store::in_memory().unwrap();
        let day = 24 * 60 * 60 * 1000;
        let [first, second, third] = [(); 3].map(|()| with_thread(&mut store).0);
        store.delete(first, 1).unwrap();
        store.delete(second, 6 * day).unwrap();
        assert!(store.was_deleted(first).unwrap());
        assert!(store.was_deleted(second).unwrap());
        store.delete(third, 8 * day).unwrap();
        assert!(!store.was_deleted(first).unwrap());
    }

    #[test]
    fn tool_call_answers_and_run_progress_save_with_old_databases() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..17]).unwrap();
        let mut store = Store::of(db, None);
        let (thread, _) = with_thread(&mut store);
        let mut store = Store::prepare(store.db, None).unwrap();
        assert_eq!(store.local(thread).unwrap().run, None);

        let mut local = store.local(thread).unwrap();
        local.run = Some(SavedRun {
            id: "run-1".to_owned(),
            acked: 3,
        });
        let question = QuestionId::made_at(4);
        let change = Change {
            events: vec![
                EventKind::Asked {
                    id: question,
                    question: "Which?".into(),
                    choices: vec![],
                    pick: None,
                    blocks: true,
                    offer: None,
                },
                EventKind::Answered {
                    id: question,
                    answer: "Red".into(),
                    device: meh_proto::id::DeviceId::made_at(1),
                    queued: false,
                    from: None,
                },
            ],
            local: Some(local.clone()),
            items: vec![],
            tool_calls: vec![SavedToolCall {
                id: "call-1".to_owned(),
                answer: serde_json::json!({"ok": true}),
            }],
            ..Change::default()
        };
        store.commit(thread, 10, &change).unwrap();
        assert_eq!(store.local(thread).unwrap().run, local.run);
        assert_eq!(
            store.tool_call_answer(thread, "call-1").unwrap(),
            Some(serde_json::json!({"ok": true}))
        );
        let ended = store.how_it_ended(thread, &question.to_string()).unwrap();
        assert!(matches!(ended, Some(EventKind::Answered { answer, .. }) if answer == "Red"));
        assert!(store.lines_not_heard(thread).unwrap().is_empty());
        store
            .commit(
                thread,
                11,
                &Change {
                    tool_calls: vec![SavedToolCall {
                        id: "call-2".to_owned(),
                        answer: serde_json::json!({"keep": true}),
                    }],
                    ..Change::default()
                },
            )
            .unwrap();
        let keep = BTreeSet::from([(thread, "call-2".to_owned())]);
        store.keep_only_tool_calls(&keep).unwrap();
        assert_eq!(store.tool_call_answer(thread, "call-1").unwrap(), None);
        assert_eq!(
            store.tool_call_answer(thread, "call-2").unwrap(),
            Some(serde_json::json!({"keep": true}))
        );
        store.delete_tool_call(thread, "call-2").unwrap();
        assert_eq!(store.tool_call_answer(thread, "call-2").unwrap(), None);
    }
}
