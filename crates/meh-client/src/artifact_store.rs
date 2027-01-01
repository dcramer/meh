use meh_link::{
    api::{
        Index,
        artifacts::{
            ArtifactEvent, ReadArtifactReply, owner_target, root_of, same_artifact_family,
            space_for_owner,
        },
    },
    placement,
};
use meh_proto::{
    artifact::{
        ArtifactDiagnostic, ArtifactSummary, ArtifactVersion, StateMutation, StateMutationOutcome,
        StateOp, apply_state_ops,
    },
    id::{ArtifactId, DeviceId, SpaceId, ThreadId},
    thread::ThreadTarget,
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
pub const DEFAULT_MAX_CACHED_SNAPSHOTS: usize = 64;
pub const DEFAULT_MAX_CACHED_BLOB_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingArtifactMutation {
    pub operation_id: String,
    pub base_state_rev: u64,
    pub base_content_version: u64,
    pub state_schema_version: u32,
    pub ops: Vec<StateOp>,
    #[serde(default)]
    pub replaced: Vec<Option<Value>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub submitted: bool,
}

struct ChangedValue {
    before: Option<Value>,
    after: Option<Value>,
}

fn apply_and_compare(state: &mut Value, ops: &[StateOp]) -> Result<Vec<ChangedValue>, String> {
    let mut changed = vec![];
    for op in ops {
        let values: Vec<(Vec<&String>, Option<Value>)> = match op {
            StateOp::Set { path, value } => vec![(path.iter().collect(), Some(value.clone()))],
            StateOp::Delete { path } => vec![(path.iter().collect(), None)],
            StateOp::Merge { path, value } => {
                let at = |key| path.iter().chain([key]).collect();
                let each = value.iter().map(|(key, its)| (at(key), Some(its.clone())));
                each.collect()
            }
            StateOp::ReplaceRoot { value } => vec![(vec![], Some(value.clone().into()))],
        };
        changed.extend(values.into_iter().map(|(path, after)| {
            let before = path.iter().try_fold(&*state, |value, key| value.get(key));
            let before = before.cloned();
            ChangedValue { before, after }
        }));
        apply_state_ops(state, std::slice::from_ref(op))?;
    }
    Ok(changed)
}

fn replaced_values(state: &mut Value, ops: &[StateOp]) -> Vec<Option<Value>> {
    let changed = apply_and_compare(state, ops).unwrap_or_default();
    changed.into_iter().map(|its| its.before).collect()
}

fn can_rebase(pending: &[PendingArtifactMutation], state: &Value, schema_version: u32) -> bool {
    let mut state = state.clone();
    pending.iter().all(|its| {
        its.state_schema_version == schema_version
            && apply_and_compare(&mut state, &its.ops).is_ok_and(|changed| {
                let fits = |(now, replaced): (&ChangedValue, &Option<Value>)| {
                    now.before == *replaced || now.before == now.after
                };
                changed.len() == its.replaced.len() && changed.iter().zip(&its.replaced).all(fits)
            })
    })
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

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedSnapshot {
    summary: ArtifactSummary,
    version: ArtifactVersion,
    confirmed_state: Value,
    confirmed_rev: u64,
    confirmed_version: u64,
    confirmed_schema_version: u32,
    #[serde(default)]
    diagnostics: Vec<ArtifactDiagnostic>,
    cached_at_ms: u64,
    last_accessed_ms: u64,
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
    pub is_cached_snapshot: bool,
    pub cached_at_ms: Option<u64>,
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
            is_cached_snapshot: false,
            cached_at_ms: None,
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
    let mut rows: Vec<&ArtifactSummary> = index
        .artifacts
        .values()
        .filter(|summary| {
            (include_archived || summary.archived_at_ms.is_none())
                && same_artifact_family(index, summary.owner, thread)
        })
        .collect();
    rows.sort_by(|a, b| {
        a.archived_at_ms
            .is_some()
            .cmp(&b.archived_at_ms.is_some())
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveArtifactTarget {
    pub thread: ThreadId,
    pub name: String,
    pub icon: &'static str,
    pub is_space: bool,
}

impl MoveArtifactTarget {
    pub fn move_label(&self) -> String {
        format!("Move to {}", self.name)
    }
}

pub fn move_targets(index: &Index, summary: &ArtifactSummary) -> Vec<MoveArtifactTarget> {
    if summary.archived_at_ms.is_some() {
        return Vec::new();
    }
    let excluding: BTreeSet<ThreadId> = [summary.owner, root_of(index, summary.owner)]
        .into_iter()
        .collect();
    move_targets_for_artifacts(index, std::slice::from_ref(summary), &excluding)
}

pub fn can_undo_move(
    index: &Index,
    previous_owner: ThreadId,
    was_sandboxed: bool,
    now_sandboxed: bool,
) -> bool {
    if !was_sandboxed && now_sandboxed {
        return false;
    }
    meh_link::api::artifacts::is_eligible_move_root(index, previous_owner)
}

pub fn move_targets_for_artifacts(
    index: &Index,
    affected: &[ArtifactSummary],
    excluding: &BTreeSet<ThreadId>,
) -> Vec<MoveArtifactTarget> {
    if affected.is_empty() {
        return Vec::new();
    }
    let mut from_targets = Vec::with_capacity(affected.len());
    for summary in affected {
        let Some(target) = owner_target(index, root_of(index, summary.owner)) else {
            return Vec::new();
        };
        from_targets.push(target);
    }
    let matches_all_groups = |cand: ThreadTarget| {
        from_targets
            .iter()
            .all(|&from| placement::shares_a_group(&index.state, from, cand))
    };
    let matches_all_devices = |dev: DeviceId| {
        affected
            .iter()
            .all(|summary| owner_device_id(index, summary).is_none_or(|d| d == dev))
    };

    let mut spaces: Vec<(String, MoveArtifactTarget)> = Vec::new();
    for (&space_id, space) in &index.spaces {
        if space.deleting
            || excluding.contains(&space.thread_id)
            || !matches_all_devices(space.owner_device_id)
        {
            continue;
        }
        if index
            .threads
            .get(&space.thread_id)
            .is_some_and(|listed| listed.summary.archived.is_some() || listed.summary.has_expired())
        {
            continue;
        }
        let cand_target = ThreadTarget::Space(space_id);
        if !crate::spaces::is_shown(index, cand_target) || !matches_all_groups(cand_target) {
            continue;
        }
        let name = if space.name.trim().is_empty() {
            "Space".to_owned()
        } else {
            space.name.clone()
        };
        spaces.push((
            name.to_lowercase(),
            MoveArtifactTarget {
                thread: space.thread_id,
                name,
                icon: crate::icons::SPACE,
                is_space: true,
            },
        ));
    }
    spaces.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.thread.cmp(&b.1.thread)));

    let mut threads: Vec<(u64, MoveArtifactTarget)> = Vec::new();
    for (&thread_id, listed) in &index.threads {
        if excluding.contains(&thread_id)
            || listed.target.space().is_some()
            || listed.summary.parent.is_some()
            || listed.summary.archived.is_some()
            || listed.summary.has_expired()
            || listed.is_hidden_automation()
            || !matches_all_devices(listed.worker)
        {
            continue;
        }
        if !matches_all_groups(listed.target) {
            continue;
        }
        let name = {
            let trimmed = listed.summary.title.trim();
            if trimmed.is_empty() {
                "Untitled".to_owned()
            } else {
                trimmed.to_owned()
            }
        };
        let icon = match listed.target {
            ThreadTarget::Project(_) => crate::icons::PROJECT,
            ThreadTarget::Chat(_) => "message-square",
            ThreadTarget::Space(_) => crate::icons::SPACE,
        };
        threads.push((
            listed.summary.last_active_ms,
            MoveArtifactTarget {
                thread: thread_id,
                name,
                icon,
                is_space: false,
            },
        ));
    }
    threads.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.thread.cmp(&b.1.thread)));

    let mut out = Vec::with_capacity(spaces.len() + threads.len());
    out.extend(spaces.into_iter().map(|(_, t)| t));
    out.extend(threads.into_iter().map(|(_, t)| t));
    out
}

pub fn owner_display_name(index: &Index, owner: ThreadId) -> String {
    if let Some(space_id) = space_for_owner(index, owner)
        && let Some(space) = index.spaces.get(&space_id)
        && !space.name.trim().is_empty()
    {
        return space.name.clone();
    }
    if let Some(listed) = index.threads.get(&owner) {
        let title = listed.summary.title.trim();
        if !title.is_empty() {
            return title.to_owned();
        }
    }
    "thread".to_owned()
}

pub fn moved_toast(index: &Index, target: ThreadId) -> String {
    format!("Moved to {}", owner_display_name(index, target))
}

pub fn affected_artifacts_for_deleting_set<'a>(
    index: &'a Index,
    deleting_threads: &BTreeSet<ThreadId>,
) -> Vec<&'a ArtifactSummary> {
    let mut out: Vec<&ArtifactSummary> = index
        .artifacts
        .values()
        .filter(|summary| {
            deleting_threads.contains(&summary.owner)
                && deleting_threads.contains(&root_of(index, summary.owner))
        })
        .collect();
    out.sort_by_key(|a| a.id);
    out
}

pub fn deleting_family_set(
    index: &Index,
    roots: impl IntoIterator<Item = ThreadId>,
) -> BTreeSet<ThreadId> {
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
    family
}

pub fn affected_artifacts_for_threads(
    index: &Index,
    roots: impl IntoIterator<Item = ThreadId>,
) -> (BTreeSet<ThreadId>, Vec<&ArtifactSummary>) {
    let family = deleting_family_set(index, roots);
    let affected = affected_artifacts_for_deleting_set(index, &family);
    (family, affected)
}

pub fn affected_artifacts_for_space(
    index: &Index,
    space: SpaceId,
    delete_children: bool,
) -> (BTreeSet<ThreadId>, Vec<&ArtifactSummary>) {
    let Some(summary) = index.spaces.get(&space) else {
        return (BTreeSet::new(), Vec::new());
    };
    let mut deleting = if delete_children {
        deleting_family_set(index, [summary.thread_id])
    } else {
        [summary.thread_id].into_iter().collect()
    };
    for (&tid, listed) in &index.threads {
        if listed
            .automation
            .is_some_and(|a| !a.promoted && a.owner == ThreadTarget::Space(space))
        {
            deleting.insert(tid);
        }
    }
    let affected = affected_artifacts_for_deleting_set(index, &deleting);
    (deleting, affected)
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

pub fn owner_device_id(index: &Index, summary: &ArtifactSummary) -> Option<DeviceId> {
    if let Some(dev) = summary.owner_device {
        return Some(dev);
    }
    let root = root_of(index, summary.owner);
    if let Some(space_id) = space_for_owner(index, root)
        && let Some(space) = index.spaces.get(&space_id)
    {
        return Some(space.owner_device_id);
    }
    index.threads.get(&root).map(|listed| listed.worker)
}

const REMOVED_DEVICE: &str = "The device it was on";

pub fn owner_offline_device(
    index: &Index,
    summary: &ArtifactSummary,
    is_up_to_date: bool,
) -> Option<String> {
    if !is_up_to_date {
        return None;
    }
    let device = owner_device_id(index, summary)?;
    if !index.state.devices.contains_key(&device) {
        return Some(REMOVED_DEVICE.to_owned());
    }
    (index.device(device).is == meh_link::api::devices::DeviceIs::Offline)
        .then(|| index.state.device_name(device))
}

pub fn offline_cached_label(device_name: &str) -> String {
    format!("{device_name} is offline · cached snapshot")
}

pub const NEEDS_A_NEWER_APP: &str = "Update meh to see this.";

pub fn offline_unavailable_label(device_name: &str) -> String {
    format!("{device_name} is offline")
}

pub fn extract_offline_device_name(
    index: &Index,
    summary: Option<&ArtifactSummary>,
    error_message: &str,
) -> String {
    if let Some(summary) = summary
        && let Some(dev) = owner_device_id(index, summary)
        && let Some(device) = index.state.devices.get(&dev)
    {
        return device.name.clone();
    }
    if let Some(name) = error_message.strip_suffix(" is offline")
        && !name.trim().is_empty()
    {
        return name.trim().to_owned();
    }
    "Owner device".to_owned()
}

pub struct ArtifactStore {
    blob_dir: Option<PathBuf>,
    snapshot_dir: Option<PathBuf>,
    pending_dir: Option<PathBuf>,
    max_cached_snapshots: usize,
    max_cached_blob_bytes: u64,
    memory_blobs: BTreeMap<String, Vec<u8>>,
    entries: BTreeMap<(DeviceId, ArtifactId), ArtifactEntry>,
    eval_paused: BTreeSet<ArtifactId>,
}

impl ArtifactStore {
    pub fn memory() -> Self {
        Self {
            blob_dir: None,
            snapshot_dir: None,
            pending_dir: None,
            max_cached_snapshots: DEFAULT_MAX_CACHED_SNAPSHOTS,
            max_cached_blob_bytes: DEFAULT_MAX_CACHED_BLOB_BYTES,
            memory_blobs: BTreeMap::new(),
            entries: BTreeMap::new(),
            eval_paused: BTreeSet::new(),
        }
    }

    pub fn on_disk(cache_dir: PathBuf, data_dir: PathBuf) -> Self {
        Self::on_disk_with_limits(
            cache_dir,
            data_dir,
            DEFAULT_MAX_CACHED_SNAPSHOTS,
            DEFAULT_MAX_CACHED_BLOB_BYTES,
        )
    }

    pub fn on_disk_with_limits(
        cache_dir: PathBuf,
        data_dir: PathBuf,
        max_cached_snapshots: usize,
        max_cached_blob_bytes: u64,
    ) -> Self {
        let blob_dir = cache_dir.join("artifact-blobs");
        let snapshot_dir = cache_dir.join("artifact-snapshots");
        let pending_dir = data_dir.join("artifact-pending");
        let _ = fs::create_dir_all(&blob_dir);
        let _ = fs::create_dir_all(&snapshot_dir);
        let _ = fs::create_dir_all(&pending_dir);
        Self {
            blob_dir: Some(blob_dir),
            snapshot_dir: Some(snapshot_dir),
            pending_dir: Some(pending_dir),
            max_cached_snapshots,
            max_cached_blob_bytes,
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

    pub fn has_cached_snapshot(&mut self, gateway: DeviceId, artifact: ArtifactId) -> bool {
        self.ensure_entry(gateway, artifact);
        self.bundle_files(gateway, artifact).is_some()
    }

    pub fn ensure_entry(&mut self, gateway: DeviceId, artifact: ArtifactId) -> &mut ArtifactEntry {
        let key = (gateway, artifact);
        if !self.entries.contains_key(&key) {
            let mut entry = ArtifactEntry::default();
            if let Some(loaded) = self.load_persisted_pending(gateway, artifact) {
                entry.pending = loaded.pending;
                entry.conflict_reason = loaded.conflict_reason;
            }
            if let Some(mut snap) = self.load_persisted_snapshot(gateway, artifact) {
                let all_blobs_present = snap
                    .version
                    .files
                    .values()
                    .all(|meta| self.has_blob(&meta.hash));
                if all_blobs_present {
                    entry.summary = Some(snap.summary.clone());
                    entry.version = Some(snap.version.clone());
                    entry.confirmed_state = snap.confirmed_state.clone();
                    entry.confirmed_rev = snap.confirmed_rev;
                    entry.confirmed_version = snap.confirmed_version;
                    entry.confirmed_schema_version = snap.confirmed_schema_version;
                    entry.diagnostics = snap.diagnostics.clone();
                    entry.is_cached_snapshot = true;
                    entry.cached_at_ms = Some(snap.cached_at_ms);
                    entry.touch_state();
                    snap.last_accessed_ms = now_epoch_ms();
                    self.write_snapshot_file(gateway, artifact, &snap);
                } else {
                    self.remove_persisted_snapshot(gateway, artifact);
                }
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
        entry.is_cached_snapshot = false;
        entry.cached_at_ms = Some(now_epoch_ms());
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
        self.persist_snapshot(gateway, artifact);
    }

    pub fn summary_of_files(
        &self,
        gateway: DeviceId,
        artifact: ArtifactId,
    ) -> Option<ArtifactSummary> {
        let entry = self.entry(gateway, artifact)?;
        Some(ArtifactSummary {
            latest_version: entry.version.as_ref()?.version,
            ..entry.summary.clone()?
        })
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
        existing.owner = summary.owner;
        existing.owner_device = summary.owner_device;
        existing.ownership_generation = summary.ownership_generation;
        existing.archived_at_ms = summary.archived_at_ms;
        existing.updated_at_ms = summary.updated_at_ms;
        existing.is_sandboxed = summary.is_sandboxed;
        existing.has_errors = summary.has_errors;
    }

    pub fn subscribe(&mut self, gateway: DeviceId, artifact: ArtifactId) -> u64 {
        let id = self.new_sender(gateway, artifact);
        let entry = self.ensure_entry(gateway, artifact);
        entry.active_subscriptions.insert(id);
        id
    }

    pub fn new_sender(&mut self, gateway: DeviceId, artifact: ArtifactId) -> u64 {
        let entry = self.ensure_entry(gateway, artifact);
        entry.next_subscription_id = entry.next_subscription_id.saturating_add(1);
        entry.next_subscription_id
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
                entry.is_cached_snapshot = false;
                entry.confirmed_rev = summary.state_rev;
                entry.confirmed_version = summary.latest_version;
                entry.confirmed_schema_version = summary.state_schema_version;
                entry.confirmed_state = state;
                entry.diagnostics = diagnostics;
                entry.summary = Some(summary);
                entry.touch_state();
                let reload_content = prev_version != 0 && prev_version != entry.confirmed_version;
                self.persist_snapshot(gateway, artifact);
                ApplyEventResult::Applied(ArtifactEventEffect {
                    reload_content,
                    state_changed: true,
                    deleted: false,
                })
            }
            ArtifactEvent::StateUpdated {
                state_rev,
                state_schema_version,
                state,
            } => {
                if state_rev <= entry.confirmed_rev {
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
                self.persist_snapshot(gateway, artifact);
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
                entry.in_flight_owner = None;
                entry.conflict_reason = None;
                entry.touch_state();
                let _ = self.persist_pending(gateway, artifact);
                self.remove_persisted_snapshot(gateway, artifact);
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
        let replaced = replaced_values(&mut preview.clone(), &ops);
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
            last.replaced.extend(replaced);
        } else {
            let made_on = entry.pending.last().map(|last| last.base_state_rev);
            entry.pending.push(PendingArtifactMutation {
                operation_id: next_operation_id(),
                base_state_rev: made_on.unwrap_or(entry.confirmed_rev),
                base_content_version: entry.confirmed_version,
                state_schema_version: entry.confirmed_schema_version,
                ops,
                replaced,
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

    pub fn has_unsent(&self, gateway: DeviceId, artifact: ArtifactId) -> bool {
        self.entry(gateway, artifact).is_some_and(|entry| {
            let is_owned = entry.in_flight.is_some() || entry.in_flight_owner.is_some();
            let is_blocked = entry.deleted || is_owned || entry.conflict_reason.is_some();
            !is_blocked && !entry.pending.is_empty()
        })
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
            entry.in_flight_owner = None;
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
                    let applied_at_rev = entry.pending.remove(pos).base_state_rev + 1;
                    for next in &mut entry.pending {
                        if next.state_schema_version == state_schema_version {
                            next.base_state_rev = next.base_state_rev.max(applied_at_rev);
                        }
                    }
                }
                if state_rev >= entry.confirmed_rev {
                    entry.confirmed_rev = state_rev;
                    entry.confirmed_schema_version = state_schema_version;
                    entry.confirmed_state = state;
                    if let Some(summary) = &mut entry.summary {
                        summary.state_rev = state_rev;
                        summary.state_schema_version = state_schema_version;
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
                if can_rebase(&entry.pending, &state, current_state_schema_version) {
                    for pending in &mut entry.pending {
                        pending.base_state_rev = current_state_rev;
                        pending.base_content_version = current_content_version;
                    }
                } else {
                    entry.conflict_reason = Some(reason);
                }
                if current_state_rev >= entry.confirmed_rev {
                    entry.confirmed_rev = current_state_rev;
                    entry.confirmed_schema_version = current_state_schema_version;
                    entry.confirmed_state = state;
                    if let Some(summary) = &mut entry.summary {
                        summary.state_rev = current_state_rev;
                        summary.state_schema_version = current_state_schema_version;
                    }
                }
            }
        }
        entry.touch_state();
        let _ = self.persist_pending(gateway, artifact);
        self.persist_snapshot(gateway, artifact);
    }

    pub fn resolve_use_latest(&mut self, gateway: DeviceId, artifact: ArtifactId) {
        if let Some(entry) = self.entries.get_mut(&(gateway, artifact)) {
            entry.pending.clear();
            entry.in_flight = None;
            entry.in_flight_owner = None;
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
        let mut state = entry.confirmed_state.clone();
        for pending in &mut entry.pending {
            pending.replaced = replaced_values(&mut state, &pending.ops);
            pending.operation_id = next_operation_id();
            pending.base_state_rev = rev;
            pending.base_content_version = version;
            pending.submitted = false;
        }
        entry.in_flight = None;
        entry.in_flight_owner = None;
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
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("couldn't prepare pending edits directory: {err}"))?;
        }
        let raw = serde_json::to_vec(&saved)
            .map_err(|err| format!("couldn't encode pending edits: {err}"))?;
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, raw).map_err(|err| format!("couldn't save pending edits: {err}"))?;
        fs::rename(&tmp, &path).map_err(|err| format!("couldn't save pending edits: {err}"))?;
        Ok(())
    }

    fn snapshot_path(&self, gateway: DeviceId, artifact: ArtifactId) -> Option<PathBuf> {
        Some(
            self.snapshot_dir
                .as_ref()?
                .join(format!("{gateway}-{artifact}.json")),
        )
    }

    fn load_persisted_snapshot(
        &self,
        gateway: DeviceId,
        artifact: ArtifactId,
    ) -> Option<PersistedSnapshot> {
        let path = self.snapshot_path(gateway, artifact)?;
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    fn write_snapshot_file(
        &self,
        gateway: DeviceId,
        artifact: ArtifactId,
        snap: &PersistedSnapshot,
    ) {
        let Some(path) = self.snapshot_path(gateway, artifact) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_vec(snap) {
            let tmp = path.with_extension("tmp");
            if fs::write(&tmp, raw).is_ok() {
                let _ = fs::rename(&tmp, &path);
            }
        }
    }

    fn persist_snapshot(&mut self, gateway: DeviceId, artifact: ArtifactId) {
        let Some(entry) = self.entries.get(&(gateway, artifact)) else {
            return;
        };
        if entry.deleted {
            return;
        }
        let (Some(summary), Some(version)) = (&entry.summary, &entry.version) else {
            return;
        };
        if version.version != entry.confirmed_version
            || version.state_schema_version != entry.confirmed_schema_version
        {
            return;
        }
        if let Some(dir) = &self.blob_dir {
            for meta in version.files.values() {
                if !is_valid_hash(&meta.hash) {
                    continue;
                }
                let target = blob_path(dir, &meta.hash);
                if !target.exists()
                    && let Some(bytes) = self.memory_blobs.get(&meta.hash)
                {
                    if let Some(parent) = target.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let tmp = target.with_extension("tmp");
                    if fs::write(&tmp, bytes).is_ok() {
                        let _ = fs::rename(&tmp, &target);
                    }
                }
            }
        }
        let now = now_epoch_ms();
        let snap = PersistedSnapshot {
            summary: summary.clone(),
            version: version.clone(),
            confirmed_state: entry.confirmed_state.clone(),
            confirmed_rev: entry.confirmed_rev,
            confirmed_version: entry.confirmed_version,
            confirmed_schema_version: entry.confirmed_schema_version,
            diagnostics: entry.diagnostics.clone(),
            cached_at_ms: entry.cached_at_ms.unwrap_or(now),
            last_accessed_ms: now,
        };
        self.write_snapshot_file(gateway, artifact, &snap);
        self.prune_snapshots();
    }

    fn remove_persisted_snapshot(&self, gateway: DeviceId, artifact: ArtifactId) {
        if let Some(path) = self.snapshot_path(gateway, artifact) {
            let _ = fs::remove_file(path);
        }
    }

    fn prune_snapshots(&mut self) {
        let Some(snap_dir) = &self.snapshot_dir else {
            return;
        };
        let Ok(read_dir) = fs::read_dir(snap_dir) else {
            return;
        };
        struct CachedSnap {
            path: PathBuf,
            last_accessed_ms: u64,
            manifest_bytes: u64,
            blobs: BTreeMap<String, u64>,
        }
        let mut items = Vec::new();
        let mut blob_refs: BTreeMap<String, (usize, u64)> = BTreeMap::new();
        let mut total_bytes: u64 = 0;
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = fs::read(&path) else {
                continue;
            };
            let Ok(parsed) = serde_json::from_slice::<PersistedSnapshot>(&raw) else {
                let _ = fs::remove_file(&path);
                continue;
            };
            let manifest_bytes = raw.len() as u64;
            total_bytes = total_bytes.saturating_add(manifest_bytes);
            let mut blobs = BTreeMap::new();
            for meta in parsed.version.files.values() {
                if blobs.insert(meta.hash.clone(), meta.bytes).is_none() {
                    let entry = blob_refs
                        .entry(meta.hash.clone())
                        .or_insert((0, meta.bytes));
                    if entry.0 == 0 {
                        total_bytes = total_bytes.saturating_add(meta.bytes);
                    }
                    entry.0 += 1;
                }
            }
            items.push(CachedSnap {
                path,
                last_accessed_ms: parsed.last_accessed_ms,
                manifest_bytes,
                blobs,
            });
        }
        items.sort_by(|a, b| {
            a.last_accessed_ms
                .cmp(&b.last_accessed_ms)
                .then_with(|| a.path.cmp(&b.path))
        });
        let mut keep_from = 0usize;
        while keep_from < items.len()
            && (items.len() - keep_from > self.max_cached_snapshots
                || (total_bytes > self.max_cached_blob_bytes && items.len() - keep_from > 1))
        {
            let evicted = &items[keep_from];
            let _ = fs::remove_file(&evicted.path);
            total_bytes = total_bytes.saturating_sub(evicted.manifest_bytes);
            for hash in evicted.blobs.keys() {
                if let Some((count, bytes)) = blob_refs.get_mut(hash) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        total_bytes = total_bytes.saturating_sub(*bytes);
                    }
                }
            }
            keep_from += 1;
        }
        let mut referenced = BTreeSet::new();
        for item in &items[keep_from..] {
            referenced.extend(item.blobs.keys().cloned());
        }
        for entry in self.entries.values() {
            if entry.active_subscriptions.is_empty() {
                continue;
            }
            if let Some(version) = &entry.version {
                for meta in version.files.values() {
                    referenced.insert(meta.hash.clone());
                }
            }
        }
        if let Some(blob_dir) = &self.blob_dir
            && let Ok(prefixes) = fs::read_dir(blob_dir)
        {
            for prefix in prefixes.flatten() {
                if let Ok(files) = fs::read_dir(prefix.path()) {
                    for file in files.flatten() {
                        let path = file.path();
                        if let Some(name) = path.file_name().and_then(|n| n.to_str())
                            && is_valid_hash(name)
                            && !referenced.contains(name)
                        {
                            let _ = fs::remove_file(path);
                        }
                    }
                }
            }
        }
        self.memory_blobs
            .retain(|hash, _| referenced.contains(hash));
    }
}

fn now_epoch_ms() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    LAST.try_update(
        std::sync::atomic::Ordering::Relaxed,
        std::sync::atomic::Ordering::Relaxed,
        |prev| Some(wall.max(prev.saturating_add(1))),
    )
    .map(|prev| wall.max(prev.saturating_add(1)))
    .unwrap_or(wall)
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
    use meh_proto::{artifact::ArtifactKind, id::ThreadId};
    use meh_testing::TestDir;

    fn sample_summary(id: ArtifactId, rev: u64, version: u64) -> ArtifactSummary {
        ArtifactSummary {
            id,
            kind: ArtifactKind::Widget,
            owner: ThreadId::made_at(1),
            owner_device: None,
            ownership_generation: 0,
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
    fn offline_snapshot_persists_across_restart_and_evicts_lru_with_blob_sweep() {
        let dir = TestDir::new();
        let gw = DeviceId::made_at(1);
        let a1 = ArtifactId::made_at(100);
        let a2 = ArtifactId::made_at(101);
        let a3 = ArtifactId::made_at(102);

        let make_reply = |id: ArtifactId, html: &[u8], state: Value| {
            let hash = sha256_hex(html);
            let mut files = BTreeMap::new();
            files.insert(
                "index.html".to_owned(),
                meh_proto::artifact::ArtifactFileMeta {
                    hash: hash.clone(),
                    mime: "text/html; charset=utf-8".to_owned(),
                    bytes: html.len() as u64,
                },
            );
            let mut blobs = BTreeMap::new();
            blobs.insert(hash, meh_link::pairing::Bytes(html.to_vec()));
            ReadArtifactReply {
                summary: sample_summary(id, 3, 2),
                version: ArtifactVersion {
                    version: 2,
                    files,
                    state_schema_version: 1,
                    state_checkpoint_hash: None,
                    note: None,
                    created_at_ms: 10,
                },
                state: Some(state),
                checkpoint_state: None,
                blobs,
                diagnostics: vec![],
            }
        };

        let mut store = ArtifactStore::on_disk_with_limits(
            dir.join("cache"),
            dir.join("data"),
            2,
            DEFAULT_MAX_CACHED_BLOB_BYTES,
        );
        store.apply_read_reply(gw, a1, make_reply(a1, b"<h1>one</h1>", json!({"v": 1})));
        store.apply_read_reply(gw, a2, make_reply(a2, b"<h1>two</h1>", json!({"v": 2})));

        let mut restarted = ArtifactStore::on_disk_with_limits(
            dir.join("cache"),
            dir.join("data"),
            2,
            DEFAULT_MAX_CACHED_BLOB_BYTES,
        );
        assert!(restarted.has_cached_snapshot(gw, a1));
        assert!(restarted.has_cached_snapshot(gw, a2));
        let entry1 = restarted.entry(gw, a1).unwrap();
        assert!(entry1.is_cached_snapshot);
        assert_eq!(entry1.confirmed_state, json!({"v": 1}));
        assert_eq!(entry1.confirmed_rev, 3);
        let files1 = restarted.bundle_files(gw, a1).unwrap();
        assert_eq!(files1["index.html"], b"<h1>one</h1>");

        restarted.apply_read_reply(gw, a2, make_reply(a2, b"<h1>two</h1>", json!({"v": 2})));
        restarted.apply_read_reply(gw, a3, make_reply(a3, b"<h1>three</h1>", json!({"v": 3})));

        let mut after_evict = ArtifactStore::on_disk_with_limits(
            dir.join("cache"),
            dir.join("data"),
            2,
            DEFAULT_MAX_CACHED_BLOB_BYTES,
        );
        assert!(!after_evict.has_cached_snapshot(gw, a1));
        assert!(after_evict.has_cached_snapshot(gw, a2));
        assert!(after_evict.has_cached_snapshot(gw, a3));
        let h1 = sha256_hex(b"<h1>one</h1>");
        assert!(after_evict.get_blob(&h1).is_none());
    }

    #[test]
    fn a_retried_change_doesnt_let_the_next_one_overwrite_what_another_did_meanwhile() {
        let gateway = DeviceId::made_at(1);
        let artifact = ArtifactId::made_at(10);
        let mut store = ArtifactStore::memory();
        let subscription = store.subscribe(gateway, artifact);
        let snapshot = ArtifactEvent::Snapshot {
            summary: sample_summary(artifact, 0, 1),
            state: json!({"x": 0}),
            diagnostics: vec![],
        };
        store.apply_event(gateway, artifact, subscription, snapshot);
        let sets = |value: i32| {
            let path = vec!["x".into()];
            let value = json!(value);
            vec![StateOp::Set { path, value }]
        };
        store.enqueue_mutation(gateway, artifact, sets(1)).unwrap();
        let first = store.next_mutation_to_send(gateway, artifact, Some(subscription));
        let first = first.unwrap().operation_id;
        store.enqueue_mutation(gateway, artifact, sets(2)).unwrap();

        let after_another = StateMutationOutcome::Applied {
            state_rev: 2,
            state_schema_version: 1,
            state: json!({"x": 99}),
        };
        store.finish_mutation_outcome(gateway, artifact, &first, after_another);
        let entry = store.entry(gateway, artifact).unwrap();
        assert_eq!(entry.confirmed_rev, 2);
        assert_eq!(entry.pending[0].base_state_rev, 1);
    }

    #[test]
    fn an_artifact_stays_offline_once_its_device_was_removed() {
        let artifact = ArtifactSummary {
            owner_device: Some(DeviceId::made_at(7)),
            ..sample_summary(ArtifactId::made_at(10), 0, 1)
        };
        let offline = owner_offline_device(&Index::default(), &artifact, true);
        assert_eq!(offline.as_deref(), Some(REMOVED_DEVICE));
    }

    #[test]
    fn files_are_shown_as_the_version_they_are_until_the_new_ones_come() {
        let gateway = DeviceId::made_at(1);
        let artifact = ArtifactId::made_at(10);
        let mut store = ArtifactStore::memory();
        let subscription = store.subscribe(gateway, artifact);
        let reply = ReadArtifactReply {
            summary: sample_summary(artifact, 0, 1),
            version: ArtifactVersion {
                version: 1,
                files: BTreeMap::new(),
                state_schema_version: 1,
                state_checkpoint_hash: None,
                note: None,
                created_at_ms: 10,
            },
            state: Some(json!({})),
            checkpoint_state: None,
            blobs: BTreeMap::new(),
            diagnostics: vec![],
        };
        store.apply_read_reply(gateway, artifact, reply);
        let summary = sample_summary(artifact, 0, 2);
        let news = ArtifactEvent::VersionUpdated { summary };
        store.apply_event(gateway, artifact, subscription, news);
        assert_eq!(store.entry(gateway, artifact).unwrap().confirmed_version, 2);
        let shown = store.summary_of_files(gateway, artifact).unwrap();
        assert_eq!(shown.latest_version, 1);
    }

    #[test]
    fn stores_open_preserves_artifact_snapshots_across_local_store_layout_cleanup() {
        let dir = TestDir::new();
        let gw = DeviceId::made_at(1);
        let a1 = ArtifactId::made_at(10);
        let html = b"<h1>persisted</h1>";
        let hash = sha256_hex(html);
        let mut files = BTreeMap::new();
        files.insert(
            "index.html".to_owned(),
            meh_proto::artifact::ArtifactFileMeta {
                hash: hash.clone(),
                mime: "text/html; charset=utf-8".to_owned(),
                bytes: html.len() as u64,
            },
        );
        let mut blobs = BTreeMap::new();
        blobs.insert(hash, meh_link::pairing::Bytes(html.to_vec()));
        let reply = ReadArtifactReply {
            summary: sample_summary(a1, 2, 1),
            version: ArtifactVersion {
                version: 1,
                files,
                state_schema_version: 1,
                state_checkpoint_hash: None,
                note: None,
                created_at_ms: 10,
            },
            state: Some(json!({"saved": true})),
            checkpoint_state: None,
            blobs,
            diagnostics: vec![],
        };

        let mut stores = crate::client_state::Stores::open(dir.as_path()).unwrap();
        stores.local.flush();
        stores.artifacts.apply_read_reply(gw, a1, reply);
        stores.local.clear();
        stores.local.flush();
        drop(stores);

        let mut reopened = crate::client_state::Stores::open(dir.as_path()).unwrap();
        reopened.local.flush();
        assert!(reopened.artifacts.has_cached_snapshot(gw, a1));
        assert_eq!(
            reopened.artifacts.bundle_files(gw, a1).unwrap()["index.html"],
            html
        );
        assert_eq!(
            reopened.artifacts.entry(gw, a1).unwrap().confirmed_state,
            json!({"saved": true})
        );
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

    fn changed(
        ops: Vec<Vec<StateOp>>,
        its: impl FnOnce(&mut StateMutationOutcome),
    ) -> (ArtifactStore, Option<StateMutation>) {
        let mut store = ArtifactStore::memory();
        let (gw, art) = (DeviceId::made_at(1), ArtifactId::made_at(4));
        let view = store.subscribe(gw, art);
        let snapshot = ArtifactEvent::Snapshot {
            summary: sample_summary(art, 3, 1),
            state: json!({"done": false, "count": 1, "list": ["a"]}),
            diagnostics: vec![],
        };
        store.apply_event(gw, art, view, snapshot);
        let mut sent = None;
        for ops in ops {
            store.enqueue_mutation(gw, art, ops).unwrap();
            sent = sent.or_else(|| store.next_mutation_to_send(gw, art, Some(view)));
        }
        let mut outcome = StateMutationOutcome::Conflict {
            current_state_rev: 4,
            current_content_version: 1,
            current_state_schema_version: 1,
            state: json!({"done": false, "count": 2, "list": ["a"]}),
            reason: "it changed".into(),
        };
        its(&mut outcome);
        let sent = sent.unwrap().operation_id;
        store.finish_mutation_outcome(gw, art, &sent, outcome);
        let next = store.next_mutation_to_send(gw, art, Some(view));
        if let Some(next) = &next {
            assert_eq!(next.operation_id, sent);
        }
        (store, next)
    }

    fn sets(path: &str, value: Value) -> Vec<StateOp> {
        let path = vec![path.to_owned()];
        vec![StateOp::Set { path, value }]
    }

    fn now(state: Value) -> impl FnOnce(&mut StateMutationOutcome) {
        move |outcome| {
            if let StateMutationOutcome::Conflict { state: its, .. } = outcome {
                *its = state;
            }
        }
    }

    #[test]
    fn a_change_is_sent_again_by_itself_if_nobody_changed_the_same_value() {
        let merge = StateOp::Merge {
            path: vec![],
            value: serde_json::from_value(json!({"done": true, "new": 1})).unwrap(),
        };
        for ops in [
            vec![sets("done", json!(true))],
            vec![sets("done", json!(true)), sets("done", json!(false))],
            vec![vec![merge]],
        ] {
            let (store, next) = changed(ops, |_| {});
            assert_eq!(next.unwrap().base_state_rev, 4);
            let entry = store.entries.values().next().unwrap();
            assert!(entry.conflict().is_none());
            assert_eq!(entry.optimistic_state()["count"], json!(2));
        }
        let same = || now(json!({"done": true, "count": 1, "list": ["a"]}));
        let (_, next) = changed(vec![sets("done", json!(true))], same());
        assert!(next.is_some(), "both made the same change");
        let both = StateOp::Merge {
            path: vec![],
            value: serde_json::from_value(json!({"done": true, "new": 1})).unwrap(),
        };
        let (_, next) = changed(vec![vec![both]], same());
        assert!(next.is_some(), "both made a part of the same change");
    }

    #[test]
    fn the_person_chooses_if_somebody_changed_the_same_value() {
        let longer = now(json!({"done": false, "count": 1, "list": ["a", "b"]}));
        let (store, next) = changed(vec![sets("list", json!(["a", "c"]))], longer);
        assert!(next.is_none());
        assert!(store.entries.values().next().unwrap().conflict().is_some());

        let theirs = now(json!({"done": false, "count": 2, "list": ["a"]}));
        let (mut store, _) = changed(vec![sets("count", json!(5))], theirs);
        let (gw, art) = *store.entries.keys().next().unwrap();
        store.resolve_retry_mine(gw, art).unwrap();
        let mine = store.next_mutation_to_send(gw, art, None).unwrap();
        let another = StateMutationOutcome::Conflict {
            current_state_rev: 5,
            current_content_version: 1,
            current_state_schema_version: 1,
            state: json!({"done": true, "count": 2, "list": ["a"]}),
            reason: "it changed".into(),
        };
        store.finish_mutation_outcome(gw, art, &mine.operation_id, another);
        assert!(store.next_mutation_to_send(gw, art, None).is_some());

        let second = vec![sets("done", json!(true)), sets("count", json!(5))];
        assert!(changed(second, |_| {}).1.is_none());

        let empty = now(json!({"done": false, "count": 1, "list": ["a"], "new": null}));
        assert!(changed(vec![sets("new", json!(1))], empty).1.is_none());

        let everything = StateOp::ReplaceRoot {
            value: serde_json::Map::new(),
        };
        assert!(changed(vec![vec![everything]], |_| {}).1.is_none());
    }

    #[test]
    fn a_change_from_a_page_that_has_a_new_version_is_sent_again_and_the_page_still_reloads() {
        let (mut store, next) = changed(vec![sets("done", json!(true))], |outcome| {
            if let StateMutationOutcome::Conflict {
                current_content_version,
                ..
            } = outcome
            {
                *current_content_version = 2;
            }
        });
        assert_eq!(next.unwrap().base_content_version, Some(2));
        let (gw, art) = *store.entries.keys().next().unwrap();
        let summary = sample_summary(art, 4, 2);
        let view = store.subscribe(gw, art);
        let effect = store.apply_event(gw, art, view, ArtifactEvent::VersionUpdated { summary });
        let ApplyEventResult::Applied(effect) = effect else {
            panic!("{effect:?}")
        };
        assert!(effect.reload_content);

        let (_, next) = changed(vec![sets("done", json!(true))], |outcome| {
            if let StateMutationOutcome::Conflict {
                current_state_schema_version,
                ..
            } = outcome
            {
                *current_state_schema_version = 2;
            }
        });
        assert!(next.is_none(), "another schema is for the person");
    }

    #[test]
    fn a_change_made_on_top_of_one_not_yet_confirmed_doesnt_overwrite_what_came_between() {
        let mut store = ArtifactStore::memory();
        let (gw, art) = (DeviceId::made_at(1), ArtifactId::made_at(4));
        let view = store.subscribe(gw, art);
        let snapshot = ArtifactEvent::Snapshot {
            summary: sample_summary(art, 1, 1),
            state: json!({"x": 0}),
            diagnostics: vec![],
        };
        store.apply_event(gw, art, view, snapshot);
        store
            .enqueue_mutation(gw, art, sets("x", json!(1)))
            .unwrap();
        let first = store.next_mutation_to_send(gw, art, Some(view)).unwrap();
        let theirs = ArtifactEvent::StateUpdated {
            state_rev: 3,
            state_schema_version: 1,
            state: json!({"x": 99}),
        };
        store.apply_event(gw, art, view, theirs);
        store
            .enqueue_mutation(gw, art, sets("x", json!(2)))
            .unwrap();
        let applied = StateMutationOutcome::Applied {
            state_rev: 2,
            state_schema_version: 1,
            state: json!({"x": 1}),
        };
        store.finish_mutation_outcome(gw, art, &first.operation_id, applied);
        let second = store.next_mutation_to_send(gw, art, Some(view)).unwrap();
        assert_eq!(second.base_state_rev, 2);
        let refused = StateMutationOutcome::Conflict {
            current_state_rev: 3,
            current_content_version: 1,
            current_state_schema_version: 1,
            state: json!({"x": 99}),
            reason: "it changed".into(),
        };
        store.finish_mutation_outcome(gw, art, &second.operation_id, refused);
        assert!(store.entry(gw, art).unwrap().conflict().is_some());
    }

    #[test]
    fn state_of_a_newer_page_isnt_kept_on_disk_with_the_old_page() {
        let dir = TestDir::new();
        let open = || ArtifactStore::on_disk(dir.join("cache"), dir.join("data"));
        let (gw, art) = (DeviceId::made_at(1), ArtifactId::made_at(4));
        let mut store = open();
        let reply = ReadArtifactReply {
            summary: sample_summary(art, 1, 1),
            version: ArtifactVersion {
                version: 1,
                files: BTreeMap::new(),
                state_schema_version: 1,
                state_checkpoint_hash: None,
                note: None,
                created_at_ms: 1,
            },
            state: Some(json!({"old": 1})),
            checkpoint_state: None,
            blobs: BTreeMap::new(),
            diagnostics: vec![],
        };
        store.apply_read_reply(gw, art, reply);
        store
            .enqueue_mutation(gw, art, sets("old", json!(2)))
            .unwrap();
        let sent = store.next_mutation_to_send(gw, art, None).unwrap();
        let refused = StateMutationOutcome::Conflict {
            current_state_rev: 2,
            current_content_version: 2,
            current_state_schema_version: 2,
            state: json!({"new": 1}),
            reason: "it changed".into(),
        };
        let applied_before_that = StateMutationOutcome::Applied {
            state_rev: 3,
            state_schema_version: 2,
            state: json!({"new": 1}),
        };
        for outcome in [refused, applied_before_that] {
            store.finish_mutation_outcome(gw, art, &sent.operation_id, outcome);
        }
        let mut restarted = open();
        assert!(restarted.has_cached_snapshot(gw, art));
        let entry = restarted.entry(gw, art).unwrap();
        assert_eq!(entry.confirmed_state, json!({"old": 1}));
    }

    #[test]
    fn a_change_from_before_the_app_noted_what_it_replaces_asks_as_it_did() {
        let old = json!({
            "operation_id": "op",
            "base_state_rev": 3,
            "base_content_version": 1,
            "state_schema_version": 1,
            "ops": [{"op": "set", "path": ["done"], "value": true}],
        });
        let old: PendingArtifactMutation = serde_json::from_value(old).unwrap();
        assert!(!can_rebase(&[old], &json!({"done": false}), 1));
    }

    #[test]
    fn an_answer_that_comes_late_doesnt_bring_back_the_state_before_a_migration() {
        let mut store = ArtifactStore::memory();
        let (gw, art) = (DeviceId::made_at(1), ArtifactId::made_at(4));
        let view = store.subscribe(gw, art);
        let mut summary = sample_summary(art, 7, 2);
        summary.state_schema_version = 2;
        let migrated = ArtifactEvent::Snapshot {
            summary,
            state: json!({"new": 7}),
            diagnostics: vec![],
        };
        store.apply_event(gw, art, view, migrated);
        let late = [
            StateMutationOutcome::Applied {
                state_rev: 6,
                state_schema_version: 1,
                state: json!({"old": 6}),
            },
            StateMutationOutcome::Conflict {
                current_state_rev: 6,
                current_content_version: 1,
                current_state_schema_version: 1,
                state: json!({"old": 6}),
                reason: "it changed".into(),
            },
        ];
        for outcome in late {
            store.finish_mutation_outcome(gw, art, "op", outcome);
        }
        let event = ArtifactEvent::StateUpdated {
            state_rev: 6,
            state_schema_version: 1,
            state: json!({"old": 6}),
        };
        let ignored = store.apply_event(gw, art, view, event);
        assert_eq!(ignored, ApplyEventResult::Ignored);
        let entry = store.entry(gw, art).unwrap();
        assert_eq!(entry.confirmed_state, json!({"new": 7}));
        assert_eq!(
            (entry.confirmed_rev, entry.confirmed_schema_version),
            (7, 2)
        );
        assert_eq!(entry.confirmed_version, 2);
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
    fn a_save_outlives_hiding_its_view_and_is_sent_again_once_its_sender_is_gone() {
        let (gw, art) = (DeviceId::made_at(1), ArtifactId::made_at(11));
        let mut store = ArtifactStore::memory();
        let view = store.subscribe(gw, art);
        let snapshot = ArtifactEvent::Snapshot {
            summary: sample_summary(art, 1, 1),
            state: json!({"n": 1}),
            diagnostics: vec![],
        };
        store.apply_event(gw, art, view, snapshot);
        let set = StateOp::Set {
            path: vec!["n".into()],
            value: json!(2),
        };
        store.enqueue_mutation(gw, art, vec![set]).unwrap();
        let sender = store.new_sender(gw, art);
        assert_ne!(sender, view);
        let sent = store.next_mutation_to_send(gw, art, Some(sender)).unwrap();

        store.unsubscribe(gw, art, view);
        assert!(!store.has_unsent(gw, art), "it's on its way");

        store.finish_mutation_transport_error(gw, art, &sent.operation_id);
        assert!(!store.has_unsent(gw, art), "its sender tries again soon");

        store.release_in_flight(gw, art, Some(sender));
        assert!(store.has_unsent(gw, art), "another view can go on with it");
        let another = store.new_sender(gw, art);
        let again = store.next_mutation_to_send(gw, art, Some(another));
        assert_eq!(again.unwrap().operation_id, sent.operation_id);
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

        index
            .state
            .chats
            .insert(chat, meh_link::shared::ChatRoom::default());
        index.state.spaces.insert(
            space,
            meh_link::shared::SpaceRef {
                name: "Meh Artifacts".into(),
                thread_id: Some(space_thread),
                group: None,
                linked_projects: Default::default(),
            },
        );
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

        let make_listed =
            |title: &str, target: meh_proto::thread::ThreadTarget, sandboxed, parent| {
                let mut summary = meh_testing::thread_summary(title, profile, 1);
                summary.is_sandboxed = sandboxed;
                summary.parent = parent;
                meh_link::api::Listed::new(worker, target, summary)
            };
        index.threads.insert(
            thread_proj,
            make_listed(
                "Alpha thread",
                meh_proto::thread::ThreadTarget::Project(proj),
                false,
                None,
            ),
        );
        index.threads.insert(
            thread_grouped,
            make_listed(
                "Work thread",
                meh_proto::thread::ThreadTarget::Project(grouped_proj),
                false,
                None,
            ),
        );
        index.threads.insert(
            thread_sandboxed,
            make_listed(
                "Sandboxed chat",
                meh_proto::thread::ThreadTarget::Chat(chat),
                true,
                None,
            ),
        );
        index.threads.insert(
            space_thread,
            make_listed(
                "Meh Artifacts",
                meh_proto::thread::ThreadTarget::Space(space),
                false,
                None,
            ),
        );
        index.threads.insert(
            space_subthread,
            make_listed(
                "Subthread",
                meh_proto::thread::ThreadTarget::Project(proj),
                false,
                Some(space_thread),
            ),
        );

        let mut a1 = sample_summary(ArtifactId::made_at(31), 1, 1);
        a1.owner = thread_proj;
        let targets = move_targets(&index, &a1);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].thread, space_thread);
        assert_eq!(targets[0].name, "Meh Artifacts");
        assert_eq!(targets[0].move_label(), "Move to Meh Artifacts");
        assert_eq!(targets[1].thread, thread_sandboxed);

        let mut a2 = sample_summary(ArtifactId::made_at(32), 1, 1);
        a2.owner = thread_grouped;
        assert!(move_targets(&index, &a2).is_empty());

        let mut a_archived = a1.clone();
        a_archived.archived_at_ms = Some(10);
        assert!(move_targets(&index, &a_archived).is_empty());

        assert_eq!(moved_toast(&index, space_thread), "Moved to Meh Artifacts");
        assert_eq!(moved_toast(&index, thread_proj), "Moved to Alpha thread");

        index.artifacts.insert(a1.id, a1);
        let (_, affected) = affected_artifacts_for_threads(&index, [thread_proj]);
        assert_eq!(affected.len(), 1);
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
        child_art.owner = child;
        index.artifacts.insert(child_art.id, child_art);
        let (_, affected) = affected_artifacts_for_threads(&index, [parent, child]);
        assert_eq!(affected.len(), 1);
        let (_, child_only) = affected_artifacts_for_threads(&index, [child]);
        assert!(child_only.is_empty());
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

    #[test]
    fn can_undo_move_and_move_targets_respect_root_sandbox_and_archived_space() {
        let mut index = Index::default();
        let worker = DeviceId::made_at(1);
        let profile = meh_proto::id::ProfileId::made_at(2);
        let proj = meh_proto::id::ProjectId::made_at(3);
        let space = meh_proto::id::SpaceId::made_at(4);
        let space_thread = ThreadId::made_at(10);
        let root_thread = ThreadId::made_at(11);
        let adopted_child = ThreadId::made_at(12);
        let other_root = ThreadId::made_at(13);

        index.state.projects.insert(proj, Default::default());
        index.spaces.insert(
            space,
            meh_link::api::SpaceSummary {
                thread_id: space_thread,
                owner_device_id: worker,
                name: "Archived Space".into(),
                group: None,
                icon: None,
                linked_projects: Default::default(),
                inputs_rev: 1,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 0,
            },
        );
        index.state.spaces = meh_link::api::spaces::refs(&index.spaces);

        let mut archived_space_sum = meh_testing::thread_summary("Archived Space", profile, 1);
        archived_space_sum.archived = Some(meh_proto::event::Archived::ByHand);
        index.threads.insert(
            space_thread,
            meh_link::api::Listed::new(worker, space, archived_space_sum),
        );
        index.threads.insert(
            root_thread,
            meh_link::api::Listed::new(
                worker,
                proj,
                meh_testing::thread_summary("Root", profile, 1),
            ),
        );
        let mut child_sum = meh_testing::thread_summary("Child", profile, 1);
        child_sum.parent = Some(root_thread);
        index.threads.insert(
            adopted_child,
            meh_link::api::Listed::new(worker, proj, child_sum),
        );
        index.threads.insert(
            other_root,
            meh_link::api::Listed::new(
                worker,
                proj,
                meh_testing::thread_summary("Other", profile, 1),
            ),
        );

        let mut child_art = sample_summary(ArtifactId::made_at(90), 1, 1);
        child_art.owner = adopted_child;
        let targets = move_targets(&index, &child_art);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].thread, other_root);

        assert!(can_undo_move(&index, root_thread, false, false));
        assert!(!can_undo_move(&index, root_thread, false, true));
        assert!(can_undo_move(&index, root_thread, true, true));
        assert!(!can_undo_move(&index, adopted_child, false, false));
        assert!(!can_undo_move(&index, space_thread, false, false));
    }

    #[test]
    fn prune_snapshots_evicts_memory_blobs_and_deduplicates_shared_blob_bytes() {
        let dir = TestDir::new();
        let cache_dir = dir.as_path().join("cache");
        let data_dir = dir.as_path().join("data");
        let gw = DeviceId::made_at(1);

        let shared_bytes = vec![b'x'; 2000];
        let shared_hash = sha256_hex(&shared_bytes);
        let unique_bytes = vec![b'y'; 2000];
        let unique_hash = sha256_hex(&unique_bytes);

        let a1 = ArtifactId::made_at(1);
        let a2 = ArtifactId::made_at(2);
        let a3 = ArtifactId::made_at(3);

        let make_reply = |id: ArtifactId, hash: &str, bytes: &[u8]| ReadArtifactReply {
            summary: sample_summary(id, 1, 1),
            version: ArtifactVersion {
                version: 1,
                files: BTreeMap::from([(
                    "index.html".into(),
                    meh_proto::artifact::ArtifactFileMeta {
                        hash: hash.to_owned(),
                        bytes: bytes.len() as u64,
                        mime: "text/html".into(),
                    },
                )]),
                state_schema_version: 1,
                state_checkpoint_hash: None,
                note: None,
                created_at_ms: 1,
            },
            state: Some(json!({"id": id.to_string()})),
            checkpoint_state: None,
            blobs: BTreeMap::from([(hash.to_owned(), meh_link::pairing::Bytes(bytes.to_vec()))]),
            diagnostics: vec![],
        };

        let mut store =
            ArtifactStore::on_disk_with_limits(cache_dir.clone(), data_dir.clone(), 4, 4000);
        store.apply_read_reply(gw, a1, make_reply(a1, &shared_hash, &shared_bytes));
        store.apply_read_reply(gw, a2, make_reply(a2, &shared_hash, &shared_bytes));
        assert!(store.snapshot_path(gw, a1).unwrap().exists());
        assert!(store.snapshot_path(gw, a2).unwrap().exists());

        store.apply_read_reply(gw, a3, make_reply(a3, &unique_hash, &unique_bytes));
        let mut store2 =
            ArtifactStore::on_disk_with_limits(cache_dir.clone(), data_dir.clone(), 1, 10_000);
        store2.apply_read_reply(gw, a3, make_reply(a3, &unique_hash, &unique_bytes));
        assert!(store2.snapshot_path(gw, a3).unwrap().exists());
        assert!(!store2.snapshot_path(gw, a1).unwrap().exists());
        assert!(!store2.snapshot_path(gw, a2).unwrap().exists());
        assert!(
            !store2.known_hashes().contains(&shared_hash),
            "evicted unreferenced blob must be dropped from memory_blobs too"
        );
    }
}
