use meh_daemon_common::private;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyKeys {
    pub(super) placeholder: String,
    pub(super) secret: String,
}

fn random_hex() -> String {
    format!("{:032x}", rand::random::<u128>())
}

impl ProxyKeys {
    pub fn generate() -> Self {
        Self {
            placeholder: format!("meh-{}", random_hex()),
            secret: random_hex(),
        }
    }

    pub fn load_or_create(file: &Path) -> io::Result<Self> {
        match fs::read(file) {
            Ok(bytes) => {
                if let Ok(keys) = serde_json::from_slice(&bytes) {
                    return Ok(keys);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let keys = Self::generate();
        private::make_empty(file)?;
        fs::write(file, serde_json::to_vec(&keys)?)?;
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn persists_proxy_keys_with_owner_only_permissions_and_regenerates_corrupt_file() {
        let folder = meh_testing::TestDir::new();
        let file = folder.join("keys.json");
        let keys = ProxyKeys::load_or_create(&file).unwrap();
        assert_eq!(ProxyKeys::load_or_create(&file).unwrap(), keys);
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        fs::write(&file, "half").unwrap();
        assert_ne!(ProxyKeys::load_or_create(&file).unwrap(), keys);
    }
}
