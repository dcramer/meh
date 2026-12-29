use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    SignIn,
    Push,
    PushAlert,
}

impl Purpose {
    fn wrap(self, message: &[u8]) -> Vec<u8> {
        let label: &[u8] = match self {
            Self::SignIn => b"meh sign-in v1\0",
            Self::Push => b"meh-push-v1\n",
            Self::PushAlert => b"meh-push-alert-v1\n",
        };
        [label, message].concat()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey([u8; 32]);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("that signature isn't right")]
pub struct BadSignature;

impl PublicKey {
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn verify(
        &self,
        purpose: Purpose,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), BadSignature> {
        let key = VerifyingKey::from_bytes(&self.0).map_err(|_| BadSignature)?;
        let signature = Signature::from_slice(signature).map_err(|_| BadSignature)?;
        key.verify_strict(&purpose.wrap(message), &signature)
            .map_err(|_| BadSignature)
    }
}

impl std::fmt::Display for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&URL_SAFE_NO_PAD.encode(self.0))
    }
}

impl std::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PublicKey({self})")
    }
}

impl Serialize for PublicKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let bytes = URL_SAFE_NO_PAD
            .decode(String::deserialize(d)?)
            .map_err(serde::de::Error::custom)?;
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| serde::de::Error::custom("a key is 32 bytes"))
    }
}

#[derive(Clone)]
#[must_use]
pub struct DeviceKey {
    key: SigningKey,
    file: Option<Arc<PathBuf>>,
}

impl PublicKey {
    pub fn thumbprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let x = URL_SAFE_NO_PAD.encode(self.0);
        let key = format!(r#"{{"crv":"Ed25519","kty":"OKP","x":"{x}"}}"#);
        let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(key));
        format!("urn:ietf:params:oauth:jwk-thumbprint:sha-256:{hash}")
    }
}

impl DeviceKey {
    pub fn generate() -> Self {
        Self {
            key: SigningKey::from_bytes(&rand::random()),
            file: None,
        }
    }

    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref().map(PathBuf::as_path)
    }

    fn kept_in(self, path: &Path) -> Self {
        Self {
            file: Some(Arc::new(path.to_owned())),
            ..self
        }
    }

    pub fn load_or_create(path: &Path) -> io::Result<Self> {
        match Self::load(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                one_at_a_time(path, || match Self::load(path) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        Self::generate().put(path)
                    }
                    loaded => loaded,
                })
            }
            loaded => loaded,
        }
    }

    fn load(path: &Path) -> io::Result<Self> {
        let bytes: [u8; 32] = fs::read(path)?
            .try_into()
            .map_err(|_| io::Error::other(format!("{} is damaged", path.display())))?;
        let key = SigningKey::from_bytes(&bytes);
        Ok(Self { key, file: None }.kept_in(path))
    }

    pub fn renew(path: &Path) -> io::Result<Self> {
        remove(path)?;
        Self::load_or_create(path)
    }

    pub fn replace(&self, path: &Path) -> io::Result<Self> {
        one_at_a_time(path, || self.put(path))
    }

    fn put(&self, path: &Path) -> io::Result<Self> {
        replace_private(path, self.key.as_bytes())?;
        Ok(self.clone().kept_in(path))
    }

    pub fn public(&self) -> PublicKey {
        PublicKey(self.key.verifying_key().to_bytes())
    }

    pub fn sign(&self, purpose: Purpose, message: &[u8]) -> Vec<u8> {
        self.key.sign(&purpose.wrap(message)).to_bytes().to_vec()
    }
}

pub fn remove(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn replace_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let new = path.with_file_name(format!(".{name}.{pid}.{seq}.new"));
    remove(&new)?;
    let replaced = write_private(&new, bytes).and_then(|()| fs::rename(&new, path));
    if replaced.is_err() {
        let _ = fs::remove_file(&new);
    }
    replaced?;
    let _ = remove(&path.with_extension("new"));
    Ok(())
}

pub(crate) fn one_at_a_time<T>(path: &Path, make: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let alone = options.open(path.with_extension("lock"))?;
    match alone.lock() {
        Err(error) if error.kind() != io::ErrorKind::Unsupported => Err(error),
        _ => make(),
    }
}

pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
pub(crate) fn at_once<T: Send>(ask: impl Fn() -> T + Sync) -> Vec<T> {
    let together = std::sync::Barrier::new(8);
    let asks = || {
        together.wait();
        ask()
    };
    std::thread::scope(|scope| {
        let asked: Vec<_> = (0..8).map(|_| scope.spawn(asks)).collect();
        asked.into_iter().map(|one| one.join().unwrap()).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_is_only_good_for_its_message_and_key() {
        let key = DeviceKey::generate();
        let signature = key.sign(Purpose::SignIn, b"hello");
        let public = key.public();
        assert_eq!(public.verify(Purpose::SignIn, b"hello", &signature), Ok(()));
        assert!(
            public
                .verify(Purpose::SignIn, b"hullo", &signature)
                .is_err()
        );
        assert!(public.verify(Purpose::SignIn, b"hello", b"short").is_err());
        let other = DeviceKey::generate().public();
        assert!(other.verify(Purpose::SignIn, b"hello", &signature).is_err());
    }

    #[test]
    fn a_replaced_file_is_private_whatever_was_there_before() {
        let dir = meh_testing::TestDir::new();
        let path = dir.join("app.json");
        fs::write(&path, b"old").unwrap();
        fs::write(path.with_extension("new"), b"left by a crash").unwrap();
        replace_private(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert!(!path.with_extension("new").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn concurrent_replace_private_never_collides() {
        let dir = meh_testing::TestDir::new();
        let path = dir.join("shared.json");
        let results = at_once(|| replace_private(&path, b"content"));
        for result in results {
            result.unwrap();
        }
        assert_eq!(fs::read(&path).unwrap(), b"content");
    }

    #[test]
    fn the_key_is_kept_and_private() {
        let dir = meh_testing::TestDir::new();
        let path = dir.join("device.key");
        let first = DeviceKey::load_or_create(&path).unwrap().public();
        assert_eq!(DeviceKey::load_or_create(&path).unwrap().public(), first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::write(&path, b"short").unwrap();
        assert!(
            DeviceKey::load_or_create(&path).is_err(),
            "never silently replaced"
        );
    }

    #[test]
    fn whoever_asks_at_the_same_time_gets_the_same_key() {
        for _ in 0..20 {
            let dir = meh_testing::TestDir::new();
            let path = dir.join("device.key");
            let keys = at_once(|| DeviceKey::load_or_create(&path).unwrap().public());
            let kept = DeviceKey::load_or_create(&path).unwrap().public();
            assert!(keys.iter().all(|key| *key == kept));
        }
    }

    #[test]
    fn a_key_is_whole_while_another_replaces_it() {
        for _ in 0..20 {
            let dir = meh_testing::TestDir::new();
            let path = dir.join("device.key");
            at_once(|| {
                let made = DeviceKey::load_or_create(&path);
                let replaced = DeviceKey::generate().replace(&path);
                assert!(made.and(replaced).is_ok());
                assert!(DeviceKey::load_or_create(&path).is_ok());
            });
        }
    }

    #[test]
    fn a_first_start_that_was_stopped_halfway_doesnt_stop_the_next() {
        let dir = meh_testing::TestDir::new();
        let path = dir.join("device.key");
        fs::write(path.with_extension("lock"), b"").unwrap();
        fs::write(path.with_extension("new"), b"half").unwrap();
        let first = DeviceKey::load_or_create(&path).unwrap().public();
        assert_eq!(DeviceKey::load_or_create(&path).unwrap().public(), first);
        assert!(!path.with_extension("new").exists());
    }

    #[test]
    fn keys_survive_json() {
        let key = DeviceKey::generate().public();
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(serde_json::from_str::<PublicKey>(&json).unwrap(), key);
        assert!(serde_json::from_str::<PublicKey>("\"AAAA\"").is_err());
    }
}
