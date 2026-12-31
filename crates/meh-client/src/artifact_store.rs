use meh_link::api::{
    Index,
    artifacts::{ArtifactEvent, ReadArtifactReply},
};
use meh_proto::{
    artifact::{
        ArtifactDiagnostic, ArtifactScope, ArtifactSummary, ArtifactVersion, StateMutation,
        StateMutationOutcome, StateOp, apply_state_ops,
    },
    id::{ArtifactId, DeviceId, ThreadId},
    ui::artifact::MAX_ARTIFACT_OPS_PER_MUTATION,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT_OP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingArtifactMutation {
    pub operation_id: String,
    pub base_state_rev: u64,
    pub base_content_version: u64,
    pub state_schema_version: u32,
    pub ops: Vec<StateOp>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub submitted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictInfo {
    pub reason: String,
    pub pending_count: usize,
    pub schema_mismatch: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedPending {
    pending: Vec<PendingArtifactMutation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conflict_reason: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ArtifactEntry {
    pub summary: Option<ArtifactSummary>,
    pub version: Option<ArtifactVersion>,
    pub confirmed_state: Value,
    pub confirmed_rev: u64,
    pub confirmed_version: u64,
    pub confirmed_schema_version: u32,
    pub state_generation: u64,
    pub diagnostics: Vec<ArtifactDiagnostic>,
    pub pending: Vec<PendingArtifactMutation>,
    pub in_flight: Option<String>,
    pub in_flight_owner: Option<u64>,
    pub conflict_reason: Option<String>,
    pub deleted: bool,
    pub next_subscription_id: u64,
    pub active_subscriptions: BTreeSet<u64>,
}

impl Default for ArtifactEntry {
    fn default() -> Self {
        Self {
            summary: None,
            version: None,
            confirmed_state: json!({}),
            confirmed_rev: 0,
            confirmed_version: 0,
            confirmed_schema_version: 1,
            state_generation: 0,
            diagnostics: Vec::new(),
            pending: Vec::new(),
            in_flight: None,
            in_flight_owner: None,
            conflict_reason: None,
            deleted: false,
            next_subscription_id: 0,
            active_subscriptions: BTreeSet::new(),
        }
    }
}

impl ArtifactEntry {
    fn touch_state(&mut self) {
        self.state_generation = self.state_generation.wrapping_add(1);
    }

    pub fn optimistic_state(&self) -> Value {
        let mut projected = self.confirmed_state.clone();
        if !projected.is_object() {
            projected = json!({});
        }
        for item in &self.pending {
            let _ = apply_state_ops(&mut projected, &item.ops);
        }
        projected
    }

    pub fn conflict(&self) -> Option<ConflictInfo> {
        let reason = self.conflict_reason.as_ref()?;
        let schema_mismatch = self
            .pending
            .first()
            .is_some_and(|p| p.state_schema_version != self.confirmed_schema_version);
        Some(ConflictInfo {
            reason: reason.clone(),
            pending_count: self.pending.len(),
            schema_mismatch,
        })
    }
}

pub fn thread_artifacts(index: &Index, thread: ThreadId) -> Vec<&ArtifactSummary> {
    thread_artifacts_filtered(index, thread, false)
}

pub fn thread_artifacts_filtered(
    index: &Index,
    thread: ThreadId,
    include_archived: bool,
) -> Vec<&ArtifactSummary> {
    let scopes = meh_link::api::artifacts::thread_artifact_scopes(index, thread);
    let mut rows: Vec<(u8, &ArtifactSummary)> = index
        .artifacts
        .values()
        .filter(|summary| {
            (include_archived || summary.archived_at_ms.is_none())
                && scopes.contains(&summary.scope)
        })
        .map(|summary| {
            let rank = match summary.scope {
                ArtifactScope::Thread(id) if id == thread => 0,
                ArtifactScope::Space(_) => 1,
                ArtifactScope::Project(_) => 2,
                ArtifactScope::Thread(_) => 3,
                ArtifactScope::Global => 4,
            };
            (rank, summary)
        })
        .collect();
    rows.sort_by(|(ra, a), (rb, b)| {
        ra.cmp(rb)
            .then_with(|| a.archived_at_ms.is_some().cmp(&b.archived_at_ms.is_some()))
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
    rows.into_iter().map(|(_, s)| s).collect()
}

pub fn global_artifacts(index: &Index, include_archived: bool) -> Vec<&ArtifactSummary> {
    let mut rows: Vec<&ArtifactSummary> = index
        .artifacts
        .values()
        .filter(|summary| {
            summary.scope == ArtifactScope::Global
                && (include_archived || summary.archived_at_ms.is_none())
        })
        .collect();
    rows.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveArtifactTarget {
    pub target: ArtifactScope,
    pub name: String,
    pub icon: &'static str,
}

impl MoveArtifactTarget {
    pub fn move_label(&self) -> String {
        format!("Move to {}", self.name)
    }

    pub fn pin_label(&self) -> String {
        format!("Move to {} & pin", self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinPromoteOption {
    pub label: String,
    pub target: ArtifactScope,
}

pub fn move_targets(index: &Index, summary: &ArtifactSummary) -> Vec<MoveArtifactTarget> {
    if summary.archived_at_ms.is_some() {
        return Vec::new();
    }
    move_targets_unfiltered(index, summary)
}

fn move_targets_unfiltered(index: &Index, summary: &ArtifactSummary) -> Vec<MoveArtifactTarget> {
    let mut out = Vec::new();
    if let ArtifactScope::Thread(thread) = summary.scope
        && let Some(listed) = index.threads.get(&thread)
    {
        let mut space = listed
            .automation
            .and_then(|auto| auto.owner.space())
            .filter(|id| index.spaces.get(id).is_some_and(|s| !s.deleting));
        if space.is_none() {
            let parent = |id| index.threads.get(&id)?.summary.parent;
            for ancestor in meh_link::api::ancestors(thread, parent) {
                if let Some(id) = index
                    .threads
                    .get(&ancestor)
                    .and_then(|anc| anc.target.space())
                    .filter(|id| index.spaces.get(id).is_some_and(|s| !s.deleting))
                {
                    space = Some(id);
                    break;
                }
            }
        }
        if let Some(space_id) = space {
            let name = index
                .spaces
                .get(&space_id)
                .map(|s| s.name.as_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("Space")
                .to_owned();
            out.push(MoveArtifactTarget {
                target: ArtifactScope::Space(space_id),
                name,
                icon: crate::icons::SPACE,
            });
        } else if let Some(project_id) = listed
            .target
            .project()
            .filter(|id| index.state.projects.contains_key(id))
        {
            out.push(MoveArtifactTarget {
                target: ArtifactScope::Project(project_id),
                name: crate::project_name(index, project_id),
                icon: crate::icons::PROJECT,
            });
        }
    }
    if can_move_to_pages(index, summary) {
        out.push(MoveArtifactTarget {
            target: ArtifactScope::Global,
            name: "Pages".to_owned(),
            icon: "layout-grid",
        });
    }
    out
}

pub fn pin_promote_options(index: &Index, summary: &ArtifactSummary) -> Vec<PinPromoteOption> {
    if !matches!(summary.scope, ArtifactScope::Thread(_)) {
        return Vec::new();
    }
    move_targets_unfiltered(index, summary)
        .into_iter()
        .map(|dest| PinPromoteOption {
            label: dest.pin_label(),
            target: dest.target,
        })
        .collect()
}

pub fn moved_toast(index: &Index, target: ArtifactScope) -> String {
    match target {
        ArtifactScope::Global => "Moved to Pages".to_owned(),
        ArtifactScope::Space(id) => {
            let name = index
                .spaces
                .get(&id)
                .map(|s| s.name.as_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("Space");
            format!("Moved to {name}")
        }
        ArtifactScope::Project(id) => format!("Moved to {}", crate::project_name(index, id)),
        ArtifactScope::Thread(_) => "Updated artifact".to_owned(),
    }
}

fn can_move_to_pages(index: &Index, summary: &ArtifactSummary) -> bool {
    if summary.scope == ArtifactScope::Global || summary.is_sandboxed {
        return false;
    }
    match summary.scope {
        ArtifactScope::Global => false,
        ArtifactScope::Thread(thread) => index.threads.get(&thread).is_some_and(|listed| {
            !listed.summary.is_sandboxed
                && index
                    .state
                    .group_of(listed.target)
                    .and_then(Option::as_ref)
                    .is_none()
        }),
        ArtifactScope::Space(space) => {
            index.spaces.get(&space).is_some_and(|sp| !sp.deleting)
                && index
                    .state
                    .group_of(meh_proto::thread::ThreadTarget::Space(space))
                    .and_then(Option::as_ref)
                    .is_none()
        }
        ArtifactScope::Project(project) => {
            index.state.projects.contains_key(&project)
                && index
                    .state
                    .group_of(meh_proto::thread::ThreadTarget::Project(project))
                    .and_then(Option::as_ref)
                    .is_none()
        }
    }
}

pub fn thread_owned_artifacts(index: &Index, root: ThreadId) -> (usize, usize) {
    threads_owned_artifacts(index, [root])
}

pub fn threads_owned_artifacts(
    index: &Index,
    roots: impl IntoIterator<Item = ThreadId>,
) -> (usize, usize) {
    let mut family: BTreeSet<ThreadId> = roots.into_iter().collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (&id, listed) in &index.threads {
            if let Some(parent) = listed.summary.parent
                && family.contains(&parent)
                && family.insert(id)
            {
                changed = true;
            }
        }
    }
    let mut total = 0usize;
    let mut unkeepable = 0usize;
    for summary in index.artifacts.values() {
        let ArtifactScope::Thread(owner) = summary.scope else {
            continue;
        };
        if !family.contains(&owner) {
            continue;
        }
        total += 1;
        let can_keep = !pin_promote_options(index, summary).is_empty();
        if !can_keep {
            unkeepable += 1;
        }
    }
    (total, unkeepable)
}

pub fn export_artifact_html(
    summary: &ArtifactSummary,
    files: &BTreeMap<String, Vec<u8>>,
    include_state: Option<&Value>,
) -> String {
    meh_artifact_bundle::bundle_standalone(&meh_artifact_bundle::BundleOptions {
        summary,
        files,
        include_state,
        target: meh_artifact_bundle::BundleTarget::Export,
    })
    .map(|bundled| bundled.html)
    .unwrap_or_else(|_| {
        files
            .get(meh_proto::artifact::INDEX_HTML)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_else(|| "<!doctype html><html><body></body></html>".to_owned())
    })
}

pub fn format_diagnostics_prompt(
    artifact_name: &str,
    version: u64,
    diagnostics: &[ArtifactDiagnostic],
) -> String {
    let mut lines = vec![format!(
        "Fix the runtime error in “{artifact_name}” (v{version}):"
    )];
    for diag in diagnostics.iter().take(5) {
        let loc = match (diag.source.as_deref(), diag.line) {
            (Some(src), Some(line)) if !src.is_empty() => format!(" ({src}:{line})"),
            (Some(src), None) if !src.is_empty() => format!(" ({src})"),
            (None, Some(line)) => format!(" (line {line})"),
            _ => String::new(),
        };
        lines.push(format!("- {}{loc}", diag.message));
    }
    if diagnostics.len() > 5 {
        lines.push(format!("- …and {} more", diagnostics.len() - 5));
    }
    lines.join("\n")
}

pub struct ArtifactStore {
    blob_dir: Option<PathBuf>,
    pending_dir: Option<PathBuf>,
    memory_blobs: BTreeMap<String, Vec<u8>>,
    entries: BTreeMap<(DeviceId, ArtifactId), ArtifactEntry>,
    eval_paused: BTreeSet<ArtifactId>,
}

impl ArtifactStore {
    pub fn memory() -> Self {
        Self {
            blob_dir: None,
            pending_dir: None,
            memory_blobs: BTreeMap::new(),
            entries: BTreeMap::new(),
            eval_paused: BTreeSet::new(),
        }
    }

    pub fn on_disk(cache_dir: PathBuf, data_dir: PathBuf) -> Self {
        let blob_dir = cache_dir.join("artifact-blobs");
        let pending_dir = data_dir.join("artifact-pending");
        let _ = fs::create_dir_all(&blob_dir);
        let _ = fs::create_dir_all(&pending_dir);
        Self {
            blob_dir: Some(blob_dir),
            pending_dir: Some(pending_dir),
            memory_blobs: BTreeMap::new(),
            entries: BTreeMap::new(),
            eval_paused: BTreeSet::new(),
        }
    }

    pub fn is_eval_paused(&self, artifact: ArtifactId) -> bool {
        self.eval_paused.contains(&artifact)
    }

    pub fn set_eval_paused(&mut self, artifact: ArtifactId, paused: bool) {
        if paused {
            self.eval_paused.insert(artifact);
        } else {
            self.eval_paused.remove(&artifact);
        }
    }

    pub fn entry(&self, gateway: DeviceId, artifact: ArtifactId) -> Option<&ArtifactEntry> {
        self.entries.get(&(gateway, artifact))
    }

    pub fn ensure_entry(&mut self, gateway: DeviceId, artifact: ArtifactId) -> &mut ArtifactEntry {
        let key = (gateway, artifact);
        if !self.entries.contains_key(&key) {
            let mut entry = ArtifactEntry::default();
            if let Some(loaded) = self.load_persisted_pending(gateway, artifact) {
                entry.pending = loaded.pending;
                entry.conflict_reason = loaded.conflict_reason;
            }
            self.entries.insert(key, entry);
        }
        self.entries.get_mut(&key).unwrap()
    }

    pub fn put_blob(&mut self, expected_hash: &str, bytes: Vec<u8>) -> bool {
        if !is_valid_hash(expected_hash) {
            return false;
        }
        let actual = sha256_hex(&bytes);
        if actual != expected_hash {
            return false;
        }
        if let Some(dir) = &self.blob_dir {
            let target = blob_path(dir, expected_hash);
            if let Some(parent) = target.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if !target.exists() {
                let tmp = target.with_extension("tmp");
                if fs::write(&tmp, &bytes).is_ok() {
                    let _ = fs::rename(&tmp, &target);
                }
            }
        }
        self.memory_blobs.insert(expected_hash.to_owned(), bytes);
        true
    }

    pub fn get_blob(&mut self, hash: &str) -> Option<Vec<u8>> {
        if !is_valid_hash(hash) {
            return None;
        }
        if let Some(bytes) = self.memory_blobs.get(hash) {
            return Some(bytes.clone());
        }
        let dir = self.blob_dir.as_ref()?;
        let path = blob_path(dir, hash);
        let bytes = fs::read(&path).ok()?;
        if sha256_hex(&bytes) != hash {
            let _ = fs::remove_file(&path);
            return None;
        }
        self.memory_blobs.insert(hash.to_owned(), bytes.clone());
        Some(bytes)
    }

    pub fn known_hashes(&self) -> BTreeSet<String> {
        let mut set: BTreeSet<String> = self.memory_blobs.keys().cloned().collect();
        if let Some(dir) = &self.blob_dir
            && let Ok(prefixes) = fs::read_dir(dir)
        {
            for prefix in prefixes.flatten() {
                if let Ok(files) = fs::read_dir(prefix.path()) {
                    for file in files.flatten() {
                        if let Some(name) = file.file_name().to_str()
                            && is_valid_hash(name)
                        {
                            set.insert(name.to_owned());
                        }
                    }
                }
            }
        }
        set
    }

    pub fn known_hashes_for(&self, gateway: DeviceId, artifact: ArtifactId) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        if let Some(entry) = self.entries.get(&(gateway, artifact))
            && let Some(version) = &entry.version
        {
            for meta in version.files.values() {
                if self.has_blob(&meta.hash) {
                    set.insert(meta.hash.clone());
                }
            }
        }
        set
    }

    fn has_blob(&self, hash: &str) -> bool {
        if !is_valid_hash(hash) {
            return false;
        }
        if self.memory_blobs.contains_key(hash) {
            return true;
        }
        self.blob_dir
            .as_ref()
            .is_some_and(|dir| blob_path(dir, hash).is_file())
    }

    pub fn bundle_files(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
    ) -> Option<BTreeMap<String, Vec<u8>>> {
        let version = self.entries.get(&(gateway, artifact))?.version.clone()?;
        let mut out = BTreeMap::new();
        for (path, meta) in &version.files {
            let bytes = self.get_blob(&meta.hash)?;
            out.insert(path.clone(), bytes);
        }
        Some(out)
    }

    pub fn preview_files_from_reply(
        &mut self,
        reply: &ReadArtifactReply,
    ) -> Option<BTreeMap<String, Vec<u8>>> {
        for (hash, bytes) in &reply.blobs {
            self.put_blob(hash, bytes.0.clone());
        }
        let mut out = BTreeMap::new();
        for (path, meta) in &reply.version.files {
            let bytes = self.get_blob(&meta.hash)?;
            out.insert(path.clone(), bytes);
        }
        Some(out)
    }

    pub fn apply_read_reply(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        reply: ReadArtifactReply,
    ) {
        for (hash, bytes) in reply.blobs {
            self.put_blob(&hash, bytes.0);
        }
        let entry = self.ensure_entry(gateway, artifact);
        if entry.deleted {
            return;
        }
        let stale_version = reply.summary.latest_version < entry.confirmed_version;
        let same_version_stale_rev = reply.summary.latest_version == entry.confirmed_version
            && reply.summary.state_schema_version == entry.confirmed_schema_version
            && reply.summary.state_rev < entry.confirmed_rev;
        if stale_version {
            return;
        }
        entry.confirmed_version = reply.summary.latest_version;
        entry.version = Some(reply.version);
        entry.diagnostics = reply.diagnostics;
        if !same_version_stale_rev {
            entry.confirmed_schema_version = reply.summary.state_schema_version;
            entry.confirmed_rev = reply.summary.state_rev;
            if let Some(state) = reply.state {
                entry.confirmed_state = state;
            }
            entry.summary = Some(reply.summary);
            entry.touch_state();
        } else {
            let mut merged = reply.summary;
            merged.state_rev = entry.confirmed_rev;
            merged.state_schema_version = entry.confirmed_schema_version;
            entry.summary = Some(merged);
        }
    }

    pub fn sync_summary_from_index(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        summary: &ArtifactSummary,
    ) {
        let Some(entry) = self.entries.get_mut(&(gateway, artifact)) else {
            return;
        };
        if entry.deleted {
            return;
        }
        let Some(existing) = &mut entry.summary else {
            return;
        };
        if summary.updated_at_ms < existing.updated_at_ms {
            return;
        }
        existing.name.clone_from(&summary.name);
        existing.icon.clone_from(&summary.icon);
        existing.scope = summary.scope;
        existing.archived_at_ms = summary.archived_at_ms;
        existing.updated_at_ms = summary.updated_at_ms;
        existing.is_sandboxed = summary.is_sandboxed;
        existing.has_errors = summary.has_errors;
    }

    pub fn subscribe(&mut self, gateway: DeviceId, artifact: ArtifactId) -> u64 {
        let entry = self.ensure_entry(gateway, artifact);
        entry.next_subscription_id = entry.next_subscription_id.saturating_add(1);
        let id = entry.next_subscription_id;
        entry.active_subscriptions.insert(id);
        id
    }

    pub fn unsubscribe(&mut self, gateway: DeviceId, artifact: ArtifactId, id: u64) {
        if let Some(entry) = self.entries.get_mut(&(gateway, artifact)) {
            entry.active_subscriptions.remove(&id);
            if entry.in_flight_owner == Some(id) {
                entry.in_flight = None;
                entry.in_flight_owner = None;
            }
        }
    }

    pub fn apply_event(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        subscription_id: u64,
        event: ArtifactEvent,
    ) -> ApplyEventResult {
        let entry = self.ensure_entry(gateway, artifact);
        if !entry.active_subscriptions.contains(&subscription_id) {
            return ApplyEventResult::StaleSubscription;
        }
        match event {
            ArtifactEvent::Snapshot {
                summary,
                state,
                diagnostics,
            } => {
                let prev_version = entry.confirmed_version;
                entry.deleted = false;
                entry.confirmed_rev = summary.state_rev;
                entry.confirmed_version = summary.latest_version;
                entry.confirmed_schema_version = summary.state_schema_version;
                entry.confirmed_state = state;
                entry.diagnostics = diagnostics;
                entry.summary = Some(summary);
                entry.touch_state();
                ApplyEventResult::Applied(ArtifactEventEffect {
                    reload_content: prev_version != 0 && prev_version != entry.confirmed_version,
                    state_changed: true,
                    deleted: false,
                })
            }
            ArtifactEvent::StateUpdated {
                state_rev,
                state_schema_version,
                state,
            } => {
                if state_rev <= entry.confirmed_rev
                    && state_schema_version == entry.confirmed_schema_version
                {
                    return ApplyEventResult::Ignored;
                }
                entry.confirmed_rev = state_rev;
                entry.confirmed_schema_version = state_schema_version;
                entry.confirmed_state = state;
                if let Some(summary) = &mut entry.summary {
                    summary.state_rev = state_rev;
                    summary.state_schema_version = state_schema_version;
                }
                entry.touch_state();
                ApplyEventResult::Applied(ArtifactEventEffect {
                    reload_content: false,
                    state_changed: true,
                    deleted: false,
                })
            }
            ArtifactEvent::VersionUpdated { summary } => {
                let content_changed = summary.latest_version != entry.confirmed_version;
                entry.confirmed_version = summary.latest_version;
                entry.confirmed_schema_version = summary.state_schema_version;
                entry.summary = Some(summary);
                ApplyEventResult::Applied(ArtifactEventEffect {
                    reload_content: content_changed,
                    state_changed: false,
                    deleted: false,
                })
            }
            ArtifactEvent::Diagnostic { diagnostic } => {
                entry.diagnostics.insert(0, diagnostic);
                if let Some(summary) = &mut entry.summary {
                    summary.has_errors = true;
                }
                ApplyEventResult::Applied(ArtifactEventEffect {
                    reload_content: false,
                    state_changed: false,
                    deleted: false,
                })
            }
            ArtifactEvent::Deleted => {
                entry.deleted = true;
                entry.pending.clear();
                entry.in_flight = None;
                entry.conflict_reason = None;
                entry.touch_state();
                let _ = self.persist_pending(gateway, artifact);
                ApplyEventResult::Applied(ArtifactEventEffect {
                    reload_content: false,
                    state_changed: false,
                    deleted: true,
                })
            }
        }
    }

    pub fn enqueue_mutation(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        ops: Vec<StateOp>,
    ) -> Result<(), String> {
        if ops.is_empty() {
            return Err("mutation ops cannot be empty".to_owned());
        }
        let entry = self.ensure_entry(gateway, artifact);
        if entry.deleted {
            return Err("artifact was deleted".to_owned());
        }
        if entry
            .summary
            .as_ref()
            .is_some_and(|s| s.archived_at_ms.is_some())
        {
            return Err("archived artifact is read-only".to_owned());
        }
        let mut preview = entry.optimistic_state();
        apply_state_ops(&mut preview, &ops)?;

        let prev_pending = entry.pending.clone();
        let can_coalesce = entry.conflict_reason.is_none()
            && entry.pending.last().is_some_and(|last| {
                !last.submitted
                    && entry.in_flight.as_deref() != Some(last.operation_id.as_str())
                    && last.ops.len() + ops.len() <= MAX_ARTIFACT_OPS_PER_MUTATION
            });

        if can_coalesce && let Some(last) = entry.pending.last_mut() {
            last.ops.extend(ops);
        } else {
            entry.pending.push(PendingArtifactMutation {
                operation_id: next_operation_id(),
                base_state_rev: entry.confirmed_rev,
                base_content_version: entry.confirmed_version,
                state_schema_version: entry.confirmed_schema_version,
                ops,
                submitted: false,
            });
        }
        if let Err(err) = self.persist_pending(gateway, artifact) {
            if let Some(entry) = self.entries.get_mut(&(gateway, artifact)) {
                entry.pending = prev_pending;
            }
            return Err(err);
        }
        if let Some(entry) = self.entries.get_mut(&(gateway, artifact)) {
            entry.touch_state();
        }
        Ok(())
    }

    pub fn next_mutation_to_send(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        owner: Option<u64>,
    ) -> Option<StateMutation> {
        let entry = self.entries.get_mut(&(gateway, artifact))?;
        if entry.deleted || entry.in_flight.is_some() || entry.conflict_reason.is_some() {
            return None;
        }
        let first = entry.pending.first_mut()?;
        if first.state_schema_version != entry.confirmed_schema_version {
            entry.conflict_reason =
                Some("artifact schema updated while local edits were pending".to_owned());
            entry.touch_state();
            let _ = self.persist_pending(gateway, artifact);
            return None;
        }
        first.submitted = true;
        let mutation = StateMutation {
            operation_id: first.operation_id.clone(),
            base_state_rev: first.base_state_rev,
            base_content_version: (first.base_content_version > 0)
                .then_some(first.base_content_version),
            state_schema_version: first.state_schema_version,
            ops: first.ops.clone(),
        };
        entry.in_flight = Some(first.operation_id.clone());
        entry.in_flight_owner = owner;
        let _ = self.persist_pending(gateway, artifact);
        Some(mutation)
    }

    pub fn release_in_flight(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        owner: Option<u64>,
    ) {
        if let Some(entry) = self.entries.get_mut(&(gateway, artifact))
            && (owner.is_none() || entry.in_flight_owner == owner)
        {
            entry.in_flight = None;
            entry.in_flight_owner = None;
        }
    }

    pub fn finish_mutation_transport_error(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        operation_id: &str,
    ) {
        if let Some(entry) = self.entries.get_mut(&(gateway, artifact))
            && entry.in_flight.as_deref() == Some(operation_id)
        {
            entry.in_flight = None;
            entry.in_flight_owner = None;
        }
    }

    pub fn finish_mutation_rejected(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        operation_id: &str,
        reason: String,
    ) {
        if let Some(entry) = self.entries.get_mut(&(gateway, artifact)) {
            if entry.in_flight.as_deref() == Some(operation_id) {
                entry.in_flight = None;
                entry.in_flight_owner = None;
            }
            entry.conflict_reason = Some(reason);
            entry.touch_state();
        }
        let _ = self.persist_pending(gateway, artifact);
    }

    pub fn finish_mutation_outcome(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        operation_id: &str,
        outcome: StateMutationOutcome,
    ) {
        let Some(entry) = self.entries.get_mut(&(gateway, artifact)) else {
            return;
        };
        if entry.in_flight.as_deref() == Some(operation_id) {
            entry.in_flight = None;
        }
        match outcome {
            StateMutationOutcome::Applied {
                state_rev,
                state_schema_version,
                state,
            } => {
                if let Some(pos) = entry
                    .pending
                    .iter()
                    .position(|p| p.operation_id == operation_id)
                {
                    entry.pending.remove(pos);
                }
                if state_rev >= entry.confirmed_rev
                    || state_schema_version != entry.confirmed_schema_version
                {
                    entry.confirmed_rev = state_rev;
                    entry.confirmed_schema_version = state_schema_version;
                    entry.confirmed_state = state;
                    if let Some(summary) = &mut entry.summary {
                        summary.state_rev = state_rev;
                        summary.state_schema_version = state_schema_version;
                    }
                }
                for next in &mut entry.pending {
                    if next.state_schema_version == state_schema_version
                        && next.base_state_rev < state_rev
                    {
                        next.base_state_rev = state_rev;
                    }
                }
                entry.conflict_reason = None;
            }
            StateMutationOutcome::Conflict {
                current_state_rev,
                current_content_version,
                current_state_schema_version,
                state,
                reason,
            } => {
                if current_state_rev >= entry.confirmed_rev
                    || current_state_schema_version != entry.confirmed_schema_version
                {
                    entry.confirmed_rev = current_state_rev;
                    entry.confirmed_version = current_content_version;
                    entry.confirmed_schema_version = current_state_schema_version;
                    entry.confirmed_state = state;
                    if let Some(summary) = &mut entry.summary {
                        summary.state_rev = current_state_rev;
                        summary.latest_version = current_content_version;
                        summary.state_schema_version = current_state_schema_version;
                    }
                }
                entry.conflict_reason = Some(reason);
            }
        }
        entry.touch_state();
        let _ = self.persist_pending(gateway, artifact);
    }

    pub fn resolve_use_latest(&mut self, gateway: DeviceId, artifact: ArtifactId) {
        if let Some(entry) = self.entries.get_mut(&(gateway, artifact)) {
            entry.pending.clear();
            entry.in_flight = None;
            entry.conflict_reason = None;
            entry.touch_state();
        }
        let _ = self.persist_pending(gateway, artifact);
    }

    pub fn resolve_retry_mine(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
    ) -> Result<(), String> {
        let Some(entry) = self.entries.get_mut(&(gateway, artifact)) else {
            return Ok(());
        };
        if entry
            .pending
            .iter()
            .any(|p| p.state_schema_version != entry.confirmed_schema_version)
        {
            return Err(
                "local edits were made for an older state schema and cannot be replayed automatically"
                    .to_owned(),
            );
        }
        let rev = entry.confirmed_rev;
        let version = entry.confirmed_version;
        for pending in &mut entry.pending {
            pending.operation_id = next_operation_id();
            pending.base_state_rev = rev;
            pending.base_content_version = version;
            pending.submitted = false;
        }
        entry.in_flight = None;
        entry.conflict_reason = None;
        entry.touch_state();
        self.persist_pending(gateway, artifact)?;
        Ok(())
    }

    fn pending_path(&self, gateway: DeviceId, artifact: ArtifactId) -> Option<PathBuf> {
        Some(
            self.pending_dir
                .as_ref()?
                .join(format!("{gateway}-{artifact}.json")),
        )
    }

    fn load_persisted_pending(
        &self,
        gateway: DeviceId,
        artifact: ArtifactId,
    ) -> Option<PersistedPending> {
        let path = self.pending_path(gateway, artifact)?;
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    fn persist_pending(&self, gateway: DeviceId, artifact: ArtifactId) -> Result<(), String> {
        let Some(path) = self.pending_path(gateway, artifact) else {
            return Ok(());
        };
        let Some(entry) = self.entries.get(&(gateway, artifact)) else {
            return Ok(());
        };
        if entry.pending.is_empty() && entry.conflict_reason.is_none() {
            match fs::remove_file(&path) {
                Ok(()) => return Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(err) => return Err(format!("couldn't clear pending edits: {err}")),
            }
        }
        let saved = PersistedPending {
            pending: entry.pending.clone(),
            conflict_reason: entry.conflict_reason.clone(),
        };
        let raw = serde_json::to_vec(&saved)
            .map_err(|err| format!("couldn't encode pending edits: {err}"))?;
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, raw).map_err(|err| format!("couldn't save pending edits: {err}"))?;
        fs::rename(&tmp, &path).map_err(|err| format!("couldn't save pending edits: {err}"))?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyEventResult {
    StaleSubscription,
    Ignored,
    Applied(ArtifactEventEffect),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArtifactEventEffect {
    pub reload_content: bool,
    pub state_changed: bool,
    pub deleted: bool,
}

fn next_operation_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = NEXT_OP_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("client-{nanos}-{seq}")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn is_valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn blob_path(root: &Path, hash: &str) -> PathBuf {
    root.join(&hash[..2]).join(hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        artifact::{ArtifactKind, ArtifactScope},
        id::ThreadId,
    };
    use meh_testing::TestDir;

    fn sample_summary(id: ArtifactId, rev: u64, version: u64) -> ArtifactSummary {
        ArtifactSummary {
            id,
            kind: ArtifactKind::Widget,
            scope: ArtifactScope::Thread(ThreadId::made_at(1)),
            name: "Map".into(),
            icon: None,
            latest_version: version,
            state_schema_version: 1,
            state_rev: rev,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1,
            updated_at_ms: 1,
            archived_at_ms: None,
        }
    }

    #[test]
    fn durable_queue_coalesces_survives_restart_and_preserves_conflicts() {
        let dir = TestDir::new();
        let gw = DeviceId::made_at(1);
        let art = ArtifactId::made_at(2);

        let mut store = ArtifactStore::on_disk(dir.join("cache"), dir.join("data"));
        let generation = store.subscribe(gw, art);
        store.apply_event(
            gw,
            art,
            generation,
            ArtifactEvent::Snapshot {
                summary: sample_summary(art, 1, 2),
                state: json!({"zoom": 1, "deposits": false}),
                diagnostics: vec![],
            },
        );

        store
            .enqueue_mutation(
                gw,
                art,
                vec![StateOp::Set {
                    path: vec!["zoom".into()],
                    value: json!(2),
                }],
            )
            .unwrap();
        let first = store
            .next_mutation_to_send(gw, art, Some(generation))
            .unwrap();
        assert_eq!(first.base_state_rev, 1);
        assert_eq!(first.base_content_version, Some(2));
        assert!(
            store
                .next_mutation_to_send(gw, art, Some(generation))
                .is_none()
        );

        store
            .enqueue_mutation(
                gw,
                art,
                vec![StateOp::Set {
                    path: vec!["zoom".into()],
                    value: json!(3),
                }],
            )
            .unwrap();
        store
            .enqueue_mutation(
                gw,
                art,
                vec![StateOp::Set {
                    path: vec!["deposits".into()],
                    value: json!(true),
                }],
            )
            .unwrap();
        assert_eq!(store.entry(gw, art).unwrap().pending.len(), 2);
        assert_eq!(
            store.entry(gw, art).unwrap().optimistic_state(),
            json!({"zoom": 3, "deposits": true})
        );

        store.finish_mutation_transport_error(gw, art, &first.operation_id);
        let retry = store
            .next_mutation_to_send(gw, art, Some(generation))
            .unwrap();
        assert_eq!(retry.operation_id, first.operation_id);

        store.finish_mutation_outcome(
            gw,
            art,
            &retry.operation_id,
            StateMutationOutcome::Conflict {
                current_state_rev: 5,
                current_content_version: 2,
                current_state_schema_version: 1,
                state: json!({"zoom": 10, "deposits": false}),
                reason: "updated elsewhere".into(),
            },
        );
        assert!(store.entry(gw, art).unwrap().conflict().is_some());
        assert!(
            store
                .next_mutation_to_send(gw, art, Some(generation))
                .is_none()
        );

        let mut reloaded = ArtifactStore::on_disk(dir.join("cache"), dir.join("data"));
        let entry = reloaded.ensure_entry(gw, art);
        assert_eq!(entry.pending.len(), 2);
        assert!(entry.conflict().is_some());

        reloaded.resolve_retry_mine(gw, art).unwrap();
        assert!(reloaded.entry(gw, art).unwrap().conflict().is_none());
        let replayed = reloaded.next_mutation_to_send(gw, art, None).unwrap();
        assert_ne!(replayed.operation_id, first.operation_id);

        reloaded.resolve_use_latest(gw, art);
        assert!(reloaded.entry(gw, art).unwrap().pending.is_empty());
    }

    #[test]
    fn submitted_mutation_is_frozen_across_transport_error_and_restart() {
        let dir = TestDir::new();
        let gw = DeviceId::made_at(1);
        let art = ArtifactId::made_at(9);

        let mut store = ArtifactStore::on_disk(dir.join("cache"), dir.join("data"));
        let generation = store.subscribe(gw, art);
        store.apply_event(
            gw,
            art,
            generation,
            ArtifactEvent::Snapshot {
                summary: sample_summary(art, 1, 1),
                state: json!({"a": 0, "b": 0}),
                diagnostics: vec![],
            },
        );
        store
            .enqueue_mutation(
                gw,
                art,
                vec![StateOp::Set {
                    path: vec!["a".into()],
                    value: json!(1),
                }],
            )
            .unwrap();
        let first = store
            .next_mutation_to_send(gw, art, Some(generation))
            .unwrap();
        store.finish_mutation_transport_error(gw, art, &first.operation_id);

        store
            .enqueue_mutation(
                gw,
                art,
                vec![StateOp::Set {
                    path: vec!["b".into()],
                    value: json!(2),
                }],
            )
            .unwrap();
        assert_eq!(store.entry(gw, art).unwrap().pending.len(), 2);
        assert_ne!(
            store.entry(gw, art).unwrap().pending[0].operation_id,
            store.entry(gw, art).unwrap().pending[1].operation_id
        );

        let mut restarted = ArtifactStore::on_disk(dir.join("cache"), dir.join("data"));
        let entry = restarted.ensure_entry(gw, art);
        assert!(entry.pending[0].submitted);
        assert_eq!(entry.pending.len(), 2);
    }

    #[test]
    fn ack_preserves_intervening_sse_conflict_and_ignores_stale_reads_after_delete() {
        let gw = DeviceId::made_at(1);
        let art = ArtifactId::made_at(10);
        let mut store = ArtifactStore::memory();
        let generation = store.subscribe(gw, art);
        store.apply_event(
            gw,
            art,
            generation,
            ArtifactEvent::Snapshot {
                summary: sample_summary(art, 10, 1),
                state: json!({"x": 0}),
                diagnostics: vec![],
            },
        );
        store
            .enqueue_mutation(
                gw,
                art,
                vec![StateOp::Set {
                    path: vec!["x".into()],
                    value: json!(1),
                }],
            )
            .unwrap();
        let first = store
            .next_mutation_to_send(gw, art, Some(generation))
            .unwrap();
        store
            .enqueue_mutation(
                gw,
                art,
                vec![StateOp::Set {
                    path: vec!["x".into()],
                    value: json!(2),
                }],
            )
            .unwrap();
        store.apply_event(
            gw,
            art,
            generation,
            ArtifactEvent::StateUpdated {
                state_rev: 12,
                state_schema_version: 1,
                state: json!({"x": 99}),
            },
        );
        store.finish_mutation_outcome(
            gw,
            art,
            &first.operation_id,
            StateMutationOutcome::Applied {
                state_rev: 11,
                state_schema_version: 1,
                state: json!({"x": 1}),
            },
        );
        assert_eq!(store.entry(gw, art).unwrap().confirmed_rev, 12);
        assert_eq!(store.entry(gw, art).unwrap().pending[0].base_state_rev, 11);

        let ignored = store.apply_event(
            gw,
            art,
            generation,
            ArtifactEvent::StateUpdated {
                state_rev: 12,
                state_schema_version: 1,
                state: json!({"x": 99}),
            },
        );
        assert_eq!(ignored, ApplyEventResult::Ignored);

        let deleted = store.apply_event(gw, art, generation, ArtifactEvent::Deleted);
        assert!(matches!(
            deleted,
            ApplyEventResult::Applied(ArtifactEventEffect { deleted: true, .. })
        ));
        store.apply_read_reply(
            gw,
            art,
            ReadArtifactReply {
                summary: sample_summary(art, 12, 1),
                version: ArtifactVersion {
                    version: 1,
                    files: BTreeMap::new(),
                    state_schema_version: 1,
                    state_checkpoint_hash: None,
                    note: None,
                    created_at_ms: 1,
                },
                state: Some(json!({"x": 99})),
                checkpoint_state: None,
                blobs: BTreeMap::new(),
                diagnostics: vec![],
            },
        );
        assert!(store.entry(gw, art).unwrap().deleted);
    }

    #[test]
    fn blob_cache_verifies_sha256_and_events_ignore_stale_state_updates_but_accept_snapshots() {
        let dir = TestDir::new();
        let mut store = ArtifactStore::on_disk(dir.join("cache"), dir.join("data"));
        let data = b"export const map = true;".to_vec();
        let hash = sha256_hex(&data);
        assert!(!store.put_blob(&"0".repeat(64), data.clone()));
        assert!(store.put_blob(&hash, data.clone()));

        let mut fresh = ArtifactStore::on_disk(dir.join("cache"), dir.join("data"));
        assert_eq!(fresh.get_blob(&hash), Some(data));
        assert!(fresh.known_hashes().contains(&hash));

        let gw = DeviceId::made_at(1);
        let art = ArtifactId::made_at(3);
        let generation = fresh.subscribe(gw, art);
        fresh.apply_event(
            gw,
            art,
            generation,
            ArtifactEvent::Snapshot {
                summary: sample_summary(art, 5, 2),
                state: json!({"v": 5}),
                diagnostics: vec![],
            },
        );
        assert_eq!(
            fresh.apply_event(
                gw,
                art,
                generation,
                ArtifactEvent::StateUpdated {
                    state_rev: 4,
                    state_schema_version: 1,
                    state: json!({"v": 4}),
                }
            ),
            ApplyEventResult::Ignored
        );
        let ApplyEventResult::Applied(restored) = fresh.apply_event(
            gw,
            art,
            generation,
            ArtifactEvent::Snapshot {
                summary: sample_summary(art, 2, 2),
                state: json!({"v": 2}),
                diagnostics: vec![],
            },
        ) else {
            panic!("expected applied snapshot");
        };
        assert!(restored.state_changed);
        assert_eq!(fresh.entry(gw, art).unwrap().confirmed_rev, 2);
    }

    #[test]
    fn two_views_share_artifact_events_and_isolate_in_flight_ownership() {
        let gw = DeviceId::made_at(1);
        let art = ArtifactId::made_at(11);
        let mut store = ArtifactStore::memory();
        let view_a = store.subscribe(gw, art);
        let view_b = store.subscribe(gw, art);
        assert_ne!(view_a, view_b);

        assert!(matches!(
            store.apply_event(
                gw,
                art,
                view_a,
                ArtifactEvent::Snapshot {
                    summary: sample_summary(art, 1, 1),
                    state: json!({"n": 1}),
                    diagnostics: vec![],
                }
            ),
            ApplyEventResult::Applied(_)
        ));
        assert!(matches!(
            store.apply_event(
                gw,
                art,
                view_b,
                ArtifactEvent::StateUpdated {
                    state_rev: 2,
                    state_schema_version: 1,
                    state: json!({"n": 2}),
                }
            ),
            ApplyEventResult::Applied(_)
        ));

        store
            .enqueue_mutation(
                gw,
                art,
                vec![StateOp::Set {
                    path: vec!["n".into()],
                    value: json!(3),
                }],
            )
            .unwrap();
        let sent = store.next_mutation_to_send(gw, art, Some(view_b)).unwrap();
        assert_eq!(
            store.entry(gw, art).unwrap().in_flight.as_deref(),
            Some(sent.operation_id.as_str())
        );

        store.unsubscribe(gw, art, view_a);
        assert_eq!(
            store.entry(gw, art).unwrap().in_flight.as_deref(),
            Some(sent.operation_id.as_str())
        );
        assert_eq!(
            store.apply_event(
                gw,
                art,
                view_a,
                ArtifactEvent::StateUpdated {
                    state_rev: 3,
                    state_schema_version: 1,
                    state: json!({"n": 3}),
                }
            ),
            ApplyEventResult::StaleSubscription
        );
        assert!(matches!(
            store.apply_event(
                gw,
                art,
                view_b,
                ArtifactEvent::StateUpdated {
                    state_rev: 3,
                    state_schema_version: 1,
                    state: json!({"n": 3}),
                }
            ),
            ApplyEventResult::Applied(_)
        ));

        store.unsubscribe(gw, art, view_b);
        assert!(store.entry(gw, art).unwrap().in_flight.is_none());
    }

    #[test]
    fn move_targets_and_pin_options_respect_scope_ancestors_sandbox_groups_and_archive() {
        let mut index = Index::default();
        let proj = meh_proto::id::ProjectId::made_at(1);
        let grouped_proj = meh_proto::id::ProjectId::made_at(2);
        let chat = meh_proto::id::ChatId::made_at(3);
        let space = meh_proto::id::SpaceId::made_at(4);
        index.state.projects.insert(
            proj,
            meh_link::shared::Project {
                name: "Alpha".into(),
                ..meh_link::shared::Project::default()
            },
        );
        index.state.projects.insert(
            grouped_proj,
            meh_link::shared::Project {
                name: "Work".into(),
                group: Some("Corp".into()),
                ..meh_link::shared::Project::default()
            },
        );

        let worker = DeviceId::made_at(10);
        let profile = meh_proto::id::ProfileId::made_at(11);
        let thread_proj = ThreadId::made_at(20);
        let thread_grouped = ThreadId::made_at(21);
        let thread_sandboxed = ThreadId::made_at(22);
        let space_thread = ThreadId::made_at(23);
        let space_subthread = ThreadId::made_at(24);

        index.spaces.insert(
            space,
            meh_link::api::SpaceSummary {
                thread_id: space_thread,
                owner_device_id: worker,
                name: "Meh Artifacts".into(),
                group: None,
                icon: None,
                linked_projects: Default::default(),
                inputs_rev: 0,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 0,
            },
        );

        let make_listed = |target: meh_proto::thread::ThreadTarget, sandboxed, parent| {
            let mut summary = meh_testing::thread_summary("T", profile, 1);
            summary.is_sandboxed = sandboxed;
            summary.parent = parent;
            meh_link::api::Listed::new(worker, target, summary)
        };
        index.threads.insert(
            thread_proj,
            make_listed(meh_proto::thread::ThreadTarget::Project(proj), false, None),
        );
        index.threads.insert(
            thread_grouped,
            make_listed(
                meh_proto::thread::ThreadTarget::Project(grouped_proj),
                false,
                None,
            ),
        );
        index.threads.insert(
            thread_sandboxed,
            make_listed(meh_proto::thread::ThreadTarget::Chat(chat), true, None),
        );
        index.threads.insert(
            space_thread,
            make_listed(meh_proto::thread::ThreadTarget::Space(space), false, None),
        );
        index.threads.insert(
            space_subthread,
            make_listed(
                meh_proto::thread::ThreadTarget::Project(proj),
                false,
                Some(space_thread),
            ),
        );

        let mut a1 = sample_summary(ArtifactId::made_at(31), 1, 1);
        a1.scope = ArtifactScope::Thread(thread_proj);
        let targets = move_targets(&index, &a1);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].target, ArtifactScope::Project(proj));
        assert_eq!(targets[0].name, "Alpha");
        assert_eq!(targets[0].move_label(), "Move to Alpha");
        assert_eq!(targets[1].target, ArtifactScope::Global);
        assert_eq!(targets[1].name, "Pages");
        assert_eq!(targets[1].move_label(), "Move to Pages");
        let opts = pin_promote_options(&index, &a1);
        assert_eq!(opts.len(), 2);
        assert_eq!(opts[0].label, "Move to Alpha & pin");
        assert_eq!(opts[1].label, "Move to Pages & pin");

        let mut a_sub = sample_summary(ArtifactId::made_at(34), 1, 1);
        a_sub.scope = ArtifactScope::Thread(space_subthread);
        let sub_targets = move_targets(&index, &a_sub);
        assert_eq!(sub_targets.len(), 2);
        assert_eq!(sub_targets[0].target, ArtifactScope::Space(space));
        assert_eq!(sub_targets[0].name, "Meh Artifacts");
        assert_eq!(sub_targets[1].target, ArtifactScope::Global);
        assert_eq!(sub_targets[1].name, "Pages");

        let mut a2 = sample_summary(ArtifactId::made_at(32), 1, 1);
        a2.scope = ArtifactScope::Thread(thread_grouped);
        let grouped_targets = move_targets(&index, &a2);
        assert_eq!(grouped_targets.len(), 1);
        assert_eq!(
            grouped_targets[0].target,
            ArtifactScope::Project(grouped_proj)
        );
        let opts_grouped = pin_promote_options(&index, &a2);
        assert_eq!(opts_grouped.len(), 1);
        assert_eq!(opts_grouped[0].label, "Move to Work & pin");

        let mut a3 = sample_summary(ArtifactId::made_at(33), 1, 1);
        a3.scope = ArtifactScope::Thread(thread_sandboxed);
        assert!(move_targets(&index, &a3).is_empty());
        assert!(pin_promote_options(&index, &a3).is_empty());

        let mut a_space = sample_summary(ArtifactId::made_at(35), 1, 1);
        a_space.scope = ArtifactScope::Space(space);
        let space_targets = move_targets(&index, &a_space);
        assert_eq!(space_targets.len(), 1);
        assert_eq!(space_targets[0].target, ArtifactScope::Global);
        assert_eq!(space_targets[0].move_label(), "Move to Pages");
        assert!(pin_promote_options(&index, &a_space).is_empty());

        let mut a_archived = a1.clone();
        a_archived.archived_at_ms = Some(10);
        assert!(move_targets(&index, &a_archived).is_empty());

        let mut a_global = sample_summary(ArtifactId::made_at(36), 1, 1);
        a_global.scope = ArtifactScope::Global;
        assert!(move_targets(&index, &a_global).is_empty());

        assert_eq!(moved_toast(&index, ArtifactScope::Global), "Moved to Pages");
        assert_eq!(
            moved_toast(&index, ArtifactScope::Space(space)),
            "Moved to Meh Artifacts"
        );
        assert_eq!(
            moved_toast(&index, ArtifactScope::Project(proj)),
            "Moved to Alpha"
        );

        index.artifacts.insert(a1.id, a1);
        index.artifacts.insert(a3.id, a3);
        assert_eq!(thread_owned_artifacts(&index, thread_proj), (1, 0));
        assert_eq!(thread_owned_artifacts(&index, thread_sandboxed), (1, 1));
    }

    #[test]
    fn export_artifact_html_inlines_assets_and_respects_state_opt_in() {
        let summary = sample_summary(ArtifactId::made_at(40), 2, 3);
        let mut files = BTreeMap::new();
        files.insert(
            meh_proto::artifact::INDEX_HTML.to_owned(),
            b"<!doctype html><html><head><link rel=\"stylesheet\" href=\"./style.css\"></head><body><script src=\"app.js\"></script></body></html>".to_vec(),
        );
        files.insert("style.css".to_owned(), b"body { color: red; }".to_vec());
        files.insert(
            "app.js".to_owned(),
            b"console.log(window.meh.state.value);".to_vec(),
        );

        let without_state = export_artifact_html(&summary, &files, None);
        assert!(without_state.contains("<style>body { color: red; }</style>"));
        assert!(without_state.contains("data:text/javascript;charset=utf-8;base64,"));
        assert!(without_state.contains("\"state\":{}"));

        let state = json!({"secret": "</script><b>ok</b>"});
        let with_state = export_artifact_html(&summary, &files, Some(&state));
        assert!(!with_state.contains("</script><b>"));
        assert!(with_state.contains("\\u003c/script\\u003e"));
    }

    #[test]
    fn preview_files_from_reply_does_not_overwrite_live_entry() {
        let mut store = ArtifactStore::memory();
        let gw = DeviceId::made_at(1);
        let art = ArtifactId::made_at(2);
        let sub = store.subscribe(gw, art);
        let live_html = b"<html>v2</html>".to_vec();
        let live_hash = sha256_hex(&live_html);
        let mut live_files = BTreeMap::new();
        live_files.insert(
            meh_proto::artifact::INDEX_HTML.to_owned(),
            meh_proto::artifact::ArtifactFileMeta {
                hash: live_hash.clone(),
                mime: "text/html".into(),
                bytes: live_html.len() as u64,
            },
        );
        let mut live_blobs = BTreeMap::new();
        live_blobs.insert(live_hash, meh_link::pairing::Bytes(live_html.clone()));
        store.apply_read_reply(
            gw,
            art,
            ReadArtifactReply {
                summary: sample_summary(art, 5, 2),
                version: ArtifactVersion {
                    version: 2,
                    files: live_files,
                    state_schema_version: 2,
                    state_checkpoint_hash: None,
                    note: None,
                    created_at_ms: 20,
                },
                state: Some(json!({"live": true})),
                checkpoint_state: None,
                blobs: live_blobs,
                diagnostics: vec![],
            },
        );

        let old_html = b"<html>v1</html>".to_vec();
        let old_hash = sha256_hex(&old_html);
        let mut old_files = BTreeMap::new();
        old_files.insert(
            meh_proto::artifact::INDEX_HTML.to_owned(),
            meh_proto::artifact::ArtifactFileMeta {
                hash: old_hash.clone(),
                mime: "text/html".into(),
                bytes: old_html.len() as u64,
            },
        );
        let mut old_blobs = BTreeMap::new();
        old_blobs.insert(old_hash, meh_link::pairing::Bytes(old_html.clone()));
        let historical = ReadArtifactReply {
            summary: sample_summary(art, 5, 2),
            version: ArtifactVersion {
                version: 1,
                files: old_files,
                state_schema_version: 1,
                state_checkpoint_hash: Some("a".repeat(64)),
                note: Some("initial".into()),
                created_at_ms: 10,
            },
            state: None,
            checkpoint_state: Some(json!({"live": false})),
            blobs: old_blobs,
            diagnostics: vec![],
        };

        let preview = store.preview_files_from_reply(&historical).unwrap();
        assert_eq!(
            preview.get(meh_proto::artifact::INDEX_HTML),
            Some(&old_html)
        );
        let entry = store.entry(gw, art).unwrap();
        assert_eq!(entry.confirmed_version, 2);
        assert_eq!(entry.confirmed_rev, 5);
        assert_eq!(entry.confirmed_state, json!({"live": true}));
        assert_eq!(
            store
                .bundle_files(gw, art)
                .unwrap()
                .get(meh_proto::artifact::INDEX_HTML),
            Some(&live_html)
        );
        store.unsubscribe(gw, art, sub);
    }

    #[test]
    fn format_diagnostics_prompt_lists_errors_cleanly() {
        let text = format_diagnostics_prompt(
            "Map",
            3,
            &[ArtifactDiagnostic {
                version: 3,
                message: "TypeError: Cannot read properties of undefined".into(),
                source: Some("artifact:/app.js".into()),
                line: Some(42),
                at_ms: 1,
            }],
        );
        assert!(text.contains("“Map” (v3)"));
        assert!(text.contains("artifact:/app.js:42"));
    }

    #[test]
    fn live_diagnostics_prepend_newest_first_and_bulk_owned_deduplicates_subthreads() {
        let mut store = ArtifactStore::memory();
        let gw = DeviceId::made_at(1);
        let art = ArtifactId::made_at(2);
        let sub = store.subscribe(gw, art);
        store.apply_event(
            gw,
            art,
            sub,
            ArtifactEvent::Snapshot {
                summary: sample_summary(art, 1, 1),
                state: json!({}),
                diagnostics: vec![ArtifactDiagnostic {
                    version: 1,
                    message: "older".into(),
                    source: None,
                    line: None,
                    at_ms: 10,
                }],
            },
        );
        store.apply_event(
            gw,
            art,
            sub,
            ArtifactEvent::Diagnostic {
                diagnostic: ArtifactDiagnostic {
                    version: 1,
                    message: "newest".into(),
                    source: None,
                    line: None,
                    at_ms: 20,
                },
            },
        );
        let diags = &store.entry(gw, art).unwrap().diagnostics;
        assert_eq!(diags[0].message, "newest");
        assert_eq!(diags[1].message, "older");
        store.unsubscribe(gw, art, sub);

        let mut index = Index::default();
        let proj = meh_proto::id::ProjectId::made_at(1);
        index.state.projects.insert(
            proj,
            meh_link::shared::Project {
                name: "P".into(),
                ..meh_link::shared::Project::default()
            },
        );
        let worker = DeviceId::made_at(10);
        let profile = meh_proto::id::ProfileId::made_at(11);
        let parent = ThreadId::made_at(30);
        let child = ThreadId::made_at(31);
        let parent_sum = meh_testing::thread_summary("Parent", profile, 1);
        let mut child_sum = meh_testing::thread_summary("Child", profile, 2);
        child_sum.parent = Some(parent);
        index.threads.insert(
            parent,
            meh_link::api::Listed::new(
                worker,
                meh_proto::thread::ThreadTarget::Project(proj),
                parent_sum,
            ),
        );
        index.threads.insert(
            child,
            meh_link::api::Listed::new(
                worker,
                meh_proto::thread::ThreadTarget::Project(proj),
                child_sum,
            ),
        );
        let mut child_art = sample_summary(ArtifactId::made_at(50), 1, 1);
        child_art.scope = ArtifactScope::Thread(child);
        index.artifacts.insert(child_art.id, child_art);
        assert_eq!(threads_owned_artifacts(&index, [parent, child]), (1, 0));
    }

    #[test]
    fn sync_summary_from_index_updates_metadata_without_clobbering_version_or_rev() {
        let mut store = ArtifactStore::memory();
        let gw = DeviceId::made_at(1);
        let art = ArtifactId::made_at(2);
        let sub = store.subscribe(gw, art);
        let mut initial = sample_summary(art, 5, 2);
        initial.name = "Original".into();
        initial.updated_at_ms = 100;
        store.apply_event(
            gw,
            art,
            sub,
            ArtifactEvent::Snapshot {
                summary: initial,
                state: json!({"k": 1}),
                diagnostics: vec![],
            },
        );

        let mut stale = sample_summary(art, 1, 1);
        stale.name = "Stale".into();
        stale.updated_at_ms = 50;
        store.sync_summary_from_index(gw, art, &stale);
        assert_eq!(
            store.entry(gw, art).unwrap().summary.as_ref().unwrap().name,
            "Original"
        );

        let mut renamed = sample_summary(art, 1, 1);
        renamed.name = "Renamed".into();
        renamed.updated_at_ms = 200;
        store.sync_summary_from_index(gw, art, &renamed);
        let entry = store.entry(gw, art).unwrap();
        assert_eq!(entry.summary.as_ref().unwrap().name, "Renamed");
        assert_eq!(entry.confirmed_version, 2);
        assert_eq!(entry.confirmed_rev, 5);
        store.unsubscribe(gw, art, sub);
    }
}
