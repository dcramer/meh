use crate::{
    build::{Build, Proof},
    notice::Notice,
    pairing::Bytes,
};
use aws_lc_rs::{
    digest,
    signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_proto::system::System;
use std::{
    collections::BTreeMap,
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

pub use meh_version::{VERSION, Version, name, name_and_commit, title};

pub const KEYS: Option<&str> = option_env!("MEH_RELEASE_KEYS");
pub const TAKES_ANY: bool = KEYS.is_none() || option_env!("MEH_DEV_BUILD").is_some();
const RELEASES: &str = "https://meh.tools/releases";
pub const LOOK: Duration = Duration::from_secs(6 * 60 * 60);
pub const MAY_BE_BEHIND: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const LARGEST_DOWNLOAD: u64 = 1024 * 1024 * 1024;
pub const STAYS_UP: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("couldn't reach {0}")]
    Unreachable(String),
    #[error("couldn't download {url}: {error}")]
    Download { url: String, error: String },
    #[error("{0} is too big to be what it should be")]
    TooBig(String),
    #[error("{0} doesn't match its checksum, so it wasn't used")]
    Checksum(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("the release isn't signed with a key of meh's, so it wasn't used")]
    Signature,
    #[error("the release has nothing for {0}")]
    System(String),
    #[error("the release doesn't say what it is")]
    Unreadable,
}

pub fn is_signed(text: &[u8], signature: &[u8], key: &str) -> bool {
    let key = STANDARD.decode(key.trim()).unwrap_or_default();
    let point = key.len().checked_sub(65).map(|start| &key[start..]);
    point.is_some_and(|point| {
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
            .verify(text, signature)
            .is_ok()
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    files: BTreeMap<String, Listed>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    pub sum: String,
    pub size: u64,
}

impl Release {
    pub(crate) fn read(text: &[u8], signature: &[u8], keys: &str) -> Result<Self, ReleaseError> {
        let mut keys = keys.split_whitespace();
        if !keys.any(|key| is_signed(text, signature, key)) {
            return Err(ReleaseError::Signature);
        }
        let text = std::str::from_utf8(text).map_err(|_| ReleaseError::Unreadable)?;
        let mut lines = text.lines();
        let version = lines
            .next()
            .and_then(|line| line.strip_prefix("mehd ")?.parse().ok());
        let version = version.ok_or(ReleaseError::Unreadable)?;
        let files = lines.filter_map(|line| {
            let mut parts = line.split("  ");
            let (sum, file) = (parts.next()?.to_owned(), parts.next()?.to_owned());
            let size = parts.next()?.parse().ok()?;
            Some((file, Listed { sum, size }))
        });
        Ok(Self {
            version,
            files: files.collect(),
        })
    }

    pub(crate) fn listed(&self, file: &str) -> Result<&Listed, ReleaseError> {
        let listed = self.files.get(file);
        listed.ok_or_else(|| ReleaseError::System(file.to_owned()))
    }
}

#[derive(Clone, Debug)]
pub struct Feed(String);

pub struct Coming(reqwest::Response, String);

impl Coming {
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>, FetchError> {
        let chunk = self.0.chunk().await.map_err(failed(&self.1))?;
        Ok(chunk.map(|bytes| bytes.to_vec()))
    }
}

impl Default for Feed {
    fn default() -> Self {
        let given = std::env::var("MEH_RELEASES").ok();
        let given = given.map(|given| given.trim_end_matches('/').to_owned());
        Self(given.unwrap_or_else(|| RELEASES.to_owned()))
    }
}

impl Feed {
    pub fn at(address: String) -> Self {
        Self(address)
    }

    pub async fn open(&self, version: Version, name: &str) -> Result<Coming, FetchError> {
        let from = format!("{}/{version}/{name}", self.0);
        let response = get(&from).await.map_err(failed(&from))?;
        Ok(Coming(response, from))
    }

    pub async fn builds(&self, notice: &Notice, keys: &str) -> Result<Vec<Build>, ReleaseError> {
        let (text, signature) = self.signed(notice.version).await?;
        let release = Release::read(&text, &signature, keys)?;
        if release.version != notice.version {
            return Err(ReleaseError::Unreadable);
        }
        let proof = Proof {
            release: String::from_utf8(text).map_err(|_| ReleaseError::Unreadable)?,
            signature: Bytes(signature),
            notice: notice.text.clone(),
        };
        let listed = System::ALL.iter().filter_map(|system| {
            let Listed { sum, size } = release.files.get(system.mehd())?;
            Some(Build {
                file: system.mehd().to_owned(),
                version: release.version.to_string(),
                sum: sum.clone(),
                size: *size,
                proof: Some(proof.clone()),
            })
        });
        Ok(listed.collect())
    }

    pub async fn notice(&self) -> Result<String, ReleaseError> {
        let notice = fetch(&format!("{}/notice", self.0)).await?;
        String::from_utf8(notice).map_err(|_| ReleaseError::Unreadable)
    }

    pub async fn get(
        &self,
        version: Version,
        name: &str,
        keys: &str,
        to: &Path,
    ) -> Result<(), ReleaseError> {
        let (text, signature) = self.signed(version).await?;
        let release = Release::read(&text, &signature, keys)?;
        if release.version != version {
            return Err(ReleaseError::Unreadable);
        }
        let from = format!("{}/{version}/{name}", self.0);
        Ok(download(&from, &release.listed(name)?.sum, to).await?)
    }

    pub async fn signed(&self, version: Version) -> Result<(Vec<u8>, Vec<u8>), ReleaseError> {
        let at = format!("{}/{version}", self.0);
        let text = fetch(&format!("{at}/release.txt")).await?;
        let signature = fetch(&format!("{at}/release.txt.sig")).await?;
        Ok((text, signature))
    }
}

pub(crate) fn failed(url: &str) -> impl Fn(reqwest::Error) -> FetchError {
    move |error| {
        if error.is_connect() || error.is_timeout() {
            let host = error.url().and_then(|url| url.host_str()).unwrap_or(url);
            return FetchError::Unreachable(host.to_owned());
        }
        FetchError::Download {
            url: url.to_owned(),
            error: std::error::Error::source(&error).map_or(error.to_string(), ToString::to_string),
        }
    }
}

async fn get(url: &str) -> reqwest::Result<reqwest::Response> {
    let http = crate::tls::internet()
        .read_timeout(Duration::from_secs(60))
        .build()?;
    http.get(url).send().await?.error_for_status()
}

pub async fn fetch(url: &str) -> Result<Vec<u8>, FetchError> {
    const MOST: usize = 64 * 1024;
    let mut response = get(url).await.map_err(failed(url))?;
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await.map_err(failed(url))? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MOST {
            return Err(FetchError::TooBig(url.to_owned()));
        }
    }
    Ok(bytes)
}

struct Begun(Option<PathBuf>);

impl Begun {
    fn stays(mut self) {
        self.0 = None;
    }
}

impl Drop for Begun {
    fn drop(&mut self) {
        if let Some(begun) = &self.0 {
            let _ = std::fs::remove_file(begun);
        }
    }
}

pub async fn download(url: &str, sum: &str, to: &Path) -> Result<(), FetchError> {
    download_at_most(LARGEST_DOWNLOAD, url, sum, to).await
}

async fn download_at_most(most: u64, url: &str, sum: &str, to: &Path) -> Result<(), FetchError> {
    let mut response = get(url).await.map_err(failed(url))?;
    match std::fs::remove_file(to) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let mut file = std::fs::File::create_new(to)?;
    let begun = Begun(Some(to.to_owned()));
    let mut left = most;
    let is_npms = sum.starts_with("sha512-");
    let kind = if is_npms {
        &digest::SHA512
    } else {
        &digest::SHA256
    };
    let mut hash = digest::Context::new(kind);
    while let Some(chunk) = response.chunk().await.map_err(failed(url))? {
        left = left
            .checked_sub(chunk.len() as u64)
            .ok_or_else(|| FetchError::TooBig(url.to_owned()))?;
        hash.update(&chunk);
        file.write_all(&chunk)?;
    }
    drop(file);
    let hash = hash.finish();
    let found = if is_npms {
        format!("sha512-{}", STANDARD.encode(hash))
    } else {
        hash.as_ref().iter().map(|b| format!("{b:02x}")).collect()
    };
    if found != sum {
        return Err(FetchError::Checksum(url.to_owned()));
    }
    begun.stays();
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aws_lc_rs::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
    };
    use meh_testing::{on_a_disk_that_stalls, until};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    pub(crate) struct Signer(EcdsaKeyPair);

    impl Signer {
        pub(crate) fn new() -> Self {
            let kind = &ECDSA_P256_SHA256_ASN1_SIGNING;
            let pair = EcdsaKeyPair::generate_pkcs8(kind, &SystemRandom::new()).unwrap();
            Self(EcdsaKeyPair::from_pkcs8(kind, pair.as_ref()).unwrap())
        }

        pub(crate) fn public(&self) -> String {
            STANDARD.encode(self.0.public_key().as_ref())
        }

        pub(crate) fn sign(&self, text: &[u8]) -> Vec<u8> {
            let signature = self.0.sign(&SystemRandom::new(), text).unwrap();
            signature.as_ref().to_vec()
        }
    }

    fn sign(text: &[u8]) -> (String, Vec<u8>) {
        let signer = Signer::new();
        (signer.public(), signer.sign(text))
    }

    #[test]
    fn only_a_signed_release_is_read() {
        let text = b"mehd 0.4.2\nabc123  mehd-linux-x64  7\ndef456  mehd-darwin-arm64  8\n";
        let (key, signature) = sign(text);
        let release = Release::read(text, &signature, &key).unwrap();
        assert_eq!(release.version.to_string(), "0.4.2");
        let listed = release.listed("mehd-linux-x64").unwrap();
        assert_eq!((listed.sum.as_str(), listed.size), ("abc123", 7));

        let changed = b"mehd 0.4.2\nevil00  mehd-linux-x64\ndef456  mehd-darwin-arm64\n";
        let (other, _) = sign(text);
        for (text, signature, key) in [
            (&changed[..], &signature[..], &*key),
            (text, &signature, &other),
            (text, &signature, ""),
            (text, b"", &key),
        ] {
            let read = Release::read(text, signature, key);
            assert!(matches!(read, Err(ReleaseError::Signature)));
        }
    }

    #[test]
    fn either_key_can_sign_a_release() {
        let text = b"mehd 0.4.2\nabc123  mehd-linux-x64\n";
        let (first, by_first) = sign(text);
        let (spare, by_spare) = sign(text);
        let (_, by_another) = sign(text);
        let keys = format!("{first} {spare}\n");
        assert!(Release::read(text, &by_first, &keys).is_ok());
        assert!(Release::read(text, &by_spare, &keys).is_ok());
        for (signature, keys) in [
            (&by_another, &*keys),
            (&by_first, &spare),
            (&by_first, " \n"),
        ] {
            let read = Release::read(text, signature, keys);
            assert!(matches!(read, Err(ReleaseError::Signature)));
        }
    }

    #[tokio::test]
    async fn a_changed_file_is_never_kept() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 1024]).await;
                let reply =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
                socket.write_all(reply).await.unwrap();
            }
        });
        let folder = meh_testing::Folder::new();
        let to = folder.join("download");
        let right = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        download(&url, right, &to).await.unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"hello");
        let refused = download(&url, &right.replace('2', "3"), &to).await;
        assert!(matches!(refused, Err(FetchError::Checksum(_))));
        assert!(!to.exists());
        let refused = download_at_most(4, &url, right, &to).await;
        assert!(matches!(refused, Err(FetchError::TooBig(_))));
        assert!(!to.exists());
        download_at_most(5, &url, right, &to).await.unwrap();
        std::fs::remove_file(&to).unwrap();
        let elsewhere = folder.join("elsewhere");
        std::fs::write(&elsewhere, "mine").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &to).unwrap();
        download(&url, right, &to).await.unwrap();
        assert!(!to.is_symlink());
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"mine");
    }

    #[test]
    fn a_download_that_broke_off_has_nothing_left_to_write() {
        on_a_disk_that_stalls(async |disk| {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/file", listener.local_addr().unwrap());
            let folder = meh_testing::Folder::new();
            let to = folder.join("download");
            let breaks_off = async {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 1024]).await;
                let head = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n";
                socket.write_all(head).await.unwrap();
                until(async || to.exists(), |is_there| *is_there).await;
                disk.stalls();
                socket.write_all(b"hel").await.unwrap();
            };
            let (broke, ()) = tokio::join!(download(&url, "", &to), breaks_off);
            assert!(
                matches!(broke, Err(FetchError::Download { .. })),
                "{broke:?}"
            );
            assert!(!to.exists());
        });
    }
}
