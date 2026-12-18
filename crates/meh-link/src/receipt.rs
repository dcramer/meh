use crate::keys::{PublicKey, replace_private};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

const LOOKS_AGAIN: Duration = Duration::from_millis(20);

#[derive(Serialize, Deserialize)]
struct Held {
    key: PublicKey,
    receipt: String,
}

pub(crate) struct Receipts {
    file: PathBuf,
    key: PublicKey,
    _alone: Option<File>,
}

impl Receipts {
    pub async fn beside(key_file: &Path, key: PublicKey) -> Self {
        let file = key_file.with_extension("receipt");
        let alone = alone(&file.with_extension("receipt.lock")).await;
        let alone = alone.inspect_err(|error| {
            tracing::warn!("exception.message" = %error, "couldn't lock this device's receipt");
        });
        Self {
            file,
            key,
            _alone: alone.ok(),
        }
    }

    pub fn last(&self) -> String {
        let held = std::fs::read(&self.file).ok();
        let held = held.and_then(|held| serde_json::from_slice::<Held>(&held).ok());
        let held = held.filter(|held| held.key == self.key);
        held.map(|held| held.receipt).unwrap_or_default()
    }

    pub fn keep(&self, receipt: String) {
        let key = self.key;
        let held = serde_json::to_vec(&Held { key, receipt }).expect("it always serializes");
        if let Err(error) = replace_private(&self.file, &held) {
            tracing::warn!("exception.message" = %error, "couldn't keep this device's receipt");
        }
    }
}

async fn alone(lock: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(lock)?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) => tokio::time::sleep(LOOKS_AGAIN).await,
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::DeviceKey;
    use tokio::time::timeout;

    #[tokio::test(start_paused = true)]
    async fn a_receipt_is_kept_for_its_own_key_and_one_holds_it_at_a_time() {
        let folder = std::env::temp_dir().join(format!("meh-receipt-{}", rand::random::<u64>()));
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("device.key");
        let (key, new) = (DeviceKey::generate(), DeviceKey::generate());
        let receipts = Receipts::beside(&path, key.public()).await;
        assert_eq!(receipts.last(), "");
        receipts.keep("one".into());
        assert_eq!(receipts.last(), "one");

        let second = Receipts::beside(&path, new.public());
        let waits = timeout(LOOKS_AGAIN * 10, second).await;
        assert!(waits.is_err(), "two could show the same receipt");
        drop(receipts);
        let renewed = Receipts::beside(&path, new.public()).await;
        assert_eq!(renewed.last(), "", "it's another key's");
        drop(renewed);

        std::fs::write(folder.join("device.receipt"), b"damaged").unwrap();
        assert_eq!(Receipts::beside(&path, key.public()).await.last(), "");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
