use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use meh_proto::artifact::MAX_BUNDLE_BYTES;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

#[derive(Clone, Debug)]
pub struct BlobStore {
    root: PathBuf,
    gc_lock: Arc<RwLock<()>>,
}

impl BlobStore {
    pub fn new(blobs_dir: PathBuf) -> Self {
        Self {
            root: blobs_dir,
            gc_lock: Arc::new(RwLock::new(())),
        }
    }

    pub fn hold_gc(&self) -> RwLockReadGuard<'_, ()> {
        self.gc_lock
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn lock_gc(&self) -> RwLockWriteGuard<'_, ()> {
        self.gc_lock
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn put(&self, raw: &[u8]) -> io::Result<String> {
        let hash = sha256_hex(raw);
        let path = self.blob_path(&hash);
        if path.exists() && matches!(self.get(&hash), Ok(Some(_))) {
            return Ok(hash);
        }
        let mut compressed = Vec::new();
        let mut encoder = GzEncoder::new(&mut compressed, Compression::fast());
        encoder.write_all(raw)?;
        encoder.finish()?;

        self.write_atomic(&path, &hash, &compressed)?;
        Ok(hash)
    }

    pub fn get(&self, hash: &str) -> io::Result<Option<Vec<u8>>> {
        if !is_valid_sha256_hex(hash) {
            return Ok(None);
        }
        let path = self.blob_path(hash);
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        decode_and_verify(hash, file).map(Some)
    }

    pub fn gc_locked(
        &self,
        _guard: &RwLockWriteGuard<'_, ()>,
        referenced: &BTreeSet<String>,
    ) -> io::Result<usize> {
        let prefixes = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        };
        let mut removed = 0usize;
        for prefix in prefixes {
            let prefix = prefix?;
            if !prefix.file_type()?.is_dir() {
                continue;
            }
            for entry in fs::read_dir(prefix.path())? {
                let entry = entry?;
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.ends_with(".tmp") && name.starts_with('.') {
                    if fs::remove_file(&path).is_ok() {
                        removed += 1;
                    }
                    continue;
                }
                let Some(hash) = name.strip_suffix(".gz") else {
                    continue;
                };
                if is_valid_sha256_hex(hash)
                    && !referenced.contains(hash)
                    && fs::remove_file(&path).is_ok()
                {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    fn write_atomic(&self, path: &Path, hash: &str, compressed: &[u8]) -> io::Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("blob path has no parent directory"))?;
        create_dir_all_synced(parent)?;

        let tmp = parent.join(format!(".{hash}.{}.tmp", rand::random::<u64>()));
        let written = (|| -> io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(compressed)?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(err) = written {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }

        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            if !matches!(self.get(hash), Ok(Some(_))) {
                return Err(err);
            }
        }
        sync_dir(parent)?;
        Ok(())
    }

    fn blob_path(&self, hash: &str) -> PathBuf {
        self.root.join(&hash[..2]).join(format!("{hash}.gz"))
    }
}

fn decode_and_verify(hash: &str, reader: impl Read) -> io::Result<Vec<u8>> {
    let mut decoder = GzDecoder::new(reader).take((MAX_BUNDLE_BYTES + 1) as u64);
    let mut raw = Vec::new();
    decoder.read_to_end(&mut raw)?;
    if raw.len() > MAX_BUNDLE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "decompressed artifact blob exceeds maximum size",
        ));
    }
    if sha256_hex(&raw) != hash {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("corrupt artifact blob: hash mismatch for {hash}"),
        ));
    }
    Ok(raw)
}

fn create_dir_all_synced(dir: &Path) -> io::Result<()> {
    if dir.exists() {
        return Ok(());
    }
    if let Some(parent) = dir.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        create_dir_all_synced(parent)?;
    }
    match fs::create_dir(dir) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
        Err(err) => return Err(err),
    }
    if let Some(parent) = dir.parent()
        && !parent.as_os_str().is_empty()
    {
        sync_dir(parent)?;
    }
    Ok(())
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}

pub fn sha256_hex(raw: &[u8]) -> String {
    let digest = Sha256::digest(raw);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn is_valid_sha256_hex(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
