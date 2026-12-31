use crate::{Gateway, Result, components::artifacts, shared::access::RequestedBy};
use meh_artifact_bundle::{BundleOptions, BundleTarget, bundle_standalone};
use meh_extensions::OfArtifact;
use meh_link::{
    api::artifacts::ArtifactBlobSelection,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    artifact::{ArtifactManifest, ArtifactSummary, ArtifactVersion, validate_rel_path},
    id::ArtifactId,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

pub const MAX_ARTIFACT_READ_BYTES: usize = 256 * 1024;
pub const MAX_BUNDLES_PER_CALL: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotIdentity {
    pub artifact_id: ArtifactId,
    pub ownership_generation: u64,
    pub version: u64,
    pub manifest_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_rev: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct ArtifactMetadataView {
    pub summary: ArtifactSummary,
    pub saved: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct PinnedArtifactSnapshot {
    pub identity: SnapshotIdentity,
    pub summary: ArtifactSummary,
    pub version: ArtifactVersion,
    pub files: BTreeMap<String, Vec<u8>>,
    pub state: Option<Value>,
    pub state_bytes: u64,
    pub saved: Option<Value>,
}

impl PinnedArtifactSnapshot {
    pub fn file_count(&self) -> usize {
        self.version.files.len()
    }

    pub fn total_bytes(&self) -> u64 {
        self.version.files.values().map(|m| m.bytes).sum()
    }

    pub fn verify_identity(&self, expected: &SnapshotIdentity) -> Result<()> {
        if self.identity.artifact_id != expected.artifact_id {
            return Err(RpcError::new(RpcErrorKind::MovedOn, "artifact identity mismatch").into());
        }
        if self.identity.ownership_generation != expected.ownership_generation {
            return Err(RpcError::new(
                RpcErrorKind::MovedOn,
                "artifact was moved since permission was requested",
            )
            .into());
        }
        if self.identity.version != expected.version {
            return Err(RpcError::new(
                RpcErrorKind::MovedOn,
                format!(
                    "artifact changed to v{} (was v{})",
                    self.identity.version, expected.version
                ),
            )
            .into());
        }
        if !expected.manifest_hash.is_empty()
            && self.identity.manifest_hash != expected.manifest_hash
        {
            return Err(RpcError::new(
                RpcErrorKind::MovedOn,
                "artifact files changed since permission was requested",
            )
            .into());
        }
        if let Some(expected_rev) = expected.state_rev
            && self.identity.state_rev != Some(expected_rev)
        {
            return Err(RpcError::new(
                RpcErrorKind::MovedOn,
                format!(
                    "artifact state changed to rev {} (was rev {expected_rev})",
                    self.identity.state_rev.unwrap_or(self.summary.state_rev)
                ),
            )
            .into());
        }
        Ok(())
    }
}

pub fn compute_manifest_hash(manifest: &ArtifactManifest) -> String {
    let mut hasher = Sha256::new();
    for (path, meta) in manifest {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(meta.hash.as_bytes());
        hasher.update(b"\0");
        hasher.update(meta.bytes.to_le_bytes());
        hasher.update(b"\0");
        hasher.update(meta.mime.as_bytes());
        hasher.update(b"\n");
    }
    sha256_hex_digest(hasher.finalize())
}

fn sha256_hex(bytes: &[u8]) -> String {
    sha256_hex_digest(Sha256::digest(bytes))
}

fn sha256_hex_digest(digest: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn load_metadata_view(
    gateway: &Gateway,
    artifact: ArtifactId,
    extension_id: &str,
) -> Result<ArtifactMetadataView> {
    gateway.with(|core| {
        core.view().read(|db| {
            Ok((|| -> Result<ArtifactMetadataView> {
                let summary = artifacts::load_summary(db, artifact)?;
                let saved = artifacts::load_extension_note(db, artifact, extension_id)?;
                Ok(ArtifactMetadataView { summary, saved })
            })())
        })?
    })
}

pub async fn load_pinned_snapshot(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    artifact: ArtifactId,
    expected_version: Option<u64>,
    expected_ownership_generation: Option<u64>,
    include_state: bool,
    extension_id: &str,
) -> Result<PinnedArtifactSnapshot> {
    let (_owner_device, data) = artifacts::fetch_worker_artifact(
        gateway,
        caller,
        meh_link::api::worker_commands::ReadArtifact {
            artifact,
            version: expected_version,
            known_state_rev: None,
            include_state,
            include_checkpoint: false,
            blobs: ArtifactBlobSelection::Missing {
                known_hashes: BTreeSet::new(),
            },
        },
    )
    .await?;

    if let Some(expected_gen) = expected_ownership_generation
        && data.summary.ownership_generation != expected_gen
    {
        return Err(RpcError::new(
            RpcErrorKind::MovedOn,
            "artifact was moved since you opened it",
        )
        .into());
    }
    if let Some(expected_ver) = expected_version
        && data.version.version != expected_ver
    {
        return Err(RpcError::new(
            RpcErrorKind::MovedOn,
            format!(
                "artifact changed to v{} (expected v{expected_ver})",
                data.version.version
            ),
        )
        .into());
    }

    let mut files = BTreeMap::new();
    for (path, meta) in &data.version.files {
        let raw = data
            .blobs
            .get(&meta.hash)
            .ok_or_else(|| RpcError::from(format!("artifact blob missing for {path}")))?;
        if sha256_hex(&raw.0) != meta.hash {
            return Err(RpcError::from(format!("corrupt artifact blob for {path}")).into());
        }
        files.insert(path.clone(), raw.0.clone());
    }

    let (summary, saved) = gateway.with(|core| {
        core.view().read(|db| {
            let indexed = artifacts::load_summary(db, artifact);
            Ok(indexed.and_then(|indexed| {
                let saved = artifacts::load_extension_note(db, artifact, extension_id)?;
                Ok((artifacts::with_indexed_owner(&indexed, data.summary), saved))
            }))
        })?
    })?;

    let state_bytes = data
        .state
        .as_ref()
        .and_then(|s| serde_json::to_vec(s).ok())
        .map_or(0, |v| v.len() as u64);

    let manifest_hash = compute_manifest_hash(&data.version.files);
    let identity = SnapshotIdentity {
        artifact_id: summary.id,
        ownership_generation: summary.ownership_generation,
        version: data.version.version,
        manifest_hash,
        state_rev: include_state.then_some(summary.state_rev),
    };

    Ok(PinnedArtifactSnapshot {
        identity,
        summary,
        version: data.version,
        files,
        state: data.state,
        state_bytes,
        saved,
    })
}

pub fn answer_snapshot_read(
    snapshot: &PinnedArtifactSnapshot,
    bundles: &Mutex<BTreeMap<String, Vec<u8>>>,
    ask: OfArtifact,
) -> std::result::Result<Value, String> {
    match ask {
        OfArtifact::ArtifactFiles => {
            let listed: Vec<_> = snapshot
                .version
                .files
                .iter()
                .map(|(path, meta)| {
                    json!({
                        "path": path,
                        "mime": meta.mime,
                        "bytes": meta.bytes,
                    })
                })
                .collect();
            Ok(json!(listed))
        }
        OfArtifact::ArtifactRead { path } => {
            let clean = validate_rel_path(&path)?;
            let meta = snapshot
                .version
                .files
                .get(&clean)
                .ok_or_else(|| format!("{clean} isn't there"))?;
            if meta.bytes as usize > MAX_ARTIFACT_READ_BYTES {
                return Ok(json!({ "too_big": true }));
            }
            let raw = snapshot
                .files
                .get(&clean)
                .ok_or_else(|| format!("{clean} isn't there"))?;
            match String::from_utf8(raw.clone()) {
                Ok(text) => Ok(json!({ "text": text })),
                Err(_) => Ok(json!({ "not_text": true })),
            }
        }
        OfArtifact::ArtifactState => Ok(snapshot.state.clone().unwrap_or_else(|| json!({}))),
        OfArtifact::ArtifactBundle { include_state } => {
            if include_state && snapshot.state.is_none() {
                return Err("this snapshot did not include saved state".to_owned());
            }
            if bundles.lock().unwrap().len() >= MAX_BUNDLES_PER_CALL {
                return Err(format!(
                    "an action can bundle at most {MAX_BUNDLES_PER_CALL} artifacts per call"
                ));
            }
            let bundled = bundle_standalone(&BundleOptions {
                summary: &snapshot.summary,
                files: &snapshot.files,
                include_state: if include_state {
                    snapshot.state.as_ref()
                } else {
                    None
                },
                target: BundleTarget::Public,
            })?;
            let mut cache = bundles.lock().unwrap();
            if cache.len() >= MAX_BUNDLES_PER_CALL {
                return Err(format!(
                    "an action can bundle at most {MAX_BUNDLES_PER_CALL} artifacts per call"
                ));
            }
            let handle = format!("bundle-{}", cache.len() + 1);
            cache.insert(handle.clone(), bundled.html.into_bytes());
            Ok(json!({
                "handle": handle,
                "bytes": bundled.bytes,
                "sha256": bundled.sha256,
                "warnings": bundled.warnings,
            }))
        }
        OfArtifact::ArtifactSave { .. } => {
            Err("this call is read-only and can't save artifact data".to_owned())
        }
    }
}
