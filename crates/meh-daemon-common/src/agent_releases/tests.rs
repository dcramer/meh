use super::{
    ReleaseSources, declared_program,
    google::{GoogleManifests, platform_name},
    npm_registry::NpmRegistry,
};
use aws_lc_rs::digest;
use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use meh_link::release::Version;
use meh_proto::{profile::Harness, system::System};
use meh_testing::{Signer, write_stub_script};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::Path,
    sync::{Arc, Mutex},
};

pub const GOOGLES: &str = "1.5.99";
pub const NEW: Version = Version::new(0, 200, 0);
pub const NEWER: Version = Version::new(0, 201, 0);

const CODEX: Harness = Harness::Codex;

pub struct Npm {
    key: Signer,
    at: String,
    pub newest: Mutex<Version>,
    pub asked: Mutex<Vec<String>>,
    pub forged: Mutex<bool>,
    pub is_away: Mutex<bool>,
    pub lags_on: Mutex<Option<&'static str>>,
    pub says: Mutex<Option<Version>>,
    pub lists: Mutex<BTreeMap<String, Value>>,
    pub holds: tokio::sync::Mutex<()>,
}

impl Npm {
    pub async fn start() -> Arc<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let npm = Arc::new(Self {
            key: Signer::new(),
            at: format!("http://{}", listener.local_addr().unwrap()),
            newest: NEW.into(),
            asked: Mutex::default(),
            forged: false.into(),
            is_away: false.into(),
            lags_on: None.into(),
            says: None.into(),
            lists: Mutex::default(),
            holds: tokio::sync::Mutex::default(),
        });
        let app = Router::new()
            .route("/{package}/{version}", get(Self::list))
            .route("/files/codex/{version}", get(Self::file))
            .route("/{manifest}", get(Self::manifest))
            .route("/repos/{owner}/{name}/releases", get(Self::releases))
            .route("/files/antigravity", get(Self::antigravity))
            .with_state(npm.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        npm
    }

    pub fn url(&self) -> &str {
        &self.at
    }

    pub fn registry(&self) -> NpmRegistry {
        NpmRegistry {
            url: self.at.clone(),
            key: self.key.public(),
            retired_key: String::new(),
        }
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    pub fn sources(&self) -> ReleaseSources {
        ReleaseSources {
            npm: self.registry(),
            google: GoogleManifests {
                url: self.at.clone(),
            },
        }
    }

    async fn releases(
        State(npm): State<Arc<Self>>,
        axum::extract::Path((owner, name)): axum::extract::Path<(String, String)>,
    ) -> Result<Json<Value>, StatusCode> {
        let list = npm.lists.lock().unwrap();
        let list = list.get(&format!("{owner}/{name}")).cloned();
        list.map(Json).ok_or(StatusCode::NOT_FOUND)
    }

    fn archive(&self, version: &str) -> Vec<u8> {
        let folder = meh_testing::TestDir::new();
        let version = version.split('-').next().unwrap();
        let says = self.says.lock().unwrap().map(|says| says.to_string());
        let says = says.unwrap_or_else(|| version.to_owned());
        write_stub_script(
            &folder.join("package").join(where_codex_is()),
            "codex",
            &format!("echo codex-cli {says}"),
        );
        packed(&folder)
    }

    async fn list(
        State(npm): State<Arc<Self>>,
        axum::extract::Path((name, version)): axum::extract::Path<(String, String)>,
    ) -> Json<Value> {
        npm.asked.lock().unwrap().push(version.clone());
        let newest = npm.newest.lock().unwrap().to_string();
        let version = if version == "latest" { newest } else { version };
        let hash = digest::digest(&digest::SHA512, &npm.archive(&version));
        let integrity = format!("sha512-{}", STANDARD.encode(hash));
        let forged = *npm.forged.lock().unwrap();
        let signed = if forged { "something else" } else { &integrity };
        let signed = format!("{name}@{version}:{signed}");
        let signature = npm.key.sign(&signed);
        Json(json!({"name": name, "version": version, "dist": {
            "tarball": format!("{}/files/codex/{version}", npm.at),
            "integrity": integrity,
            "signatures": [{
                "keyid": "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U",
                "sig": STANDARD.encode(signature),
            }],
        }}))
    }

    async fn manifest(
        State(npm): State<Arc<Self>>,
        axum::extract::Path(name): axum::extract::Path<String>,
    ) -> Json<Value> {
        if let Some(all) = npm.lists.lock().unwrap().get(&name) {
            return Json(all.clone());
        }
        let lags_on = npm.lags_on.lock().unwrap().map(platform_name);
        let lags = lags_on.is_some_and(|its| name == format!("{its}.json"));
        let version = if lags { "1.5.98" } else { GOOGLES };
        npm.asked.lock().unwrap().push(name);
        drop(npm.holds.lock().await);
        let whole = digest::digest(&digest::SHA512, &antigravity(GOOGLES));
        let forged = *npm.forged.lock().unwrap();
        let sum = if forged {
            "00".repeat(64)
        } else {
            hex(whole.as_ref())
        };
        Json(json!({"version": version, "sha512": sum,
            "url": format!("{}/files/antigravity", npm.at)}))
    }

    async fn antigravity() -> Vec<u8> {
        antigravity(GOOGLES)
    }

    async fn file(
        State(npm): State<Arc<Self>>,
        axum::extract::Path(version): axum::extract::Path<String>,
    ) -> Vec<u8> {
        npm.archive(&version)
    }
}

pub fn where_codex_is() -> &'static Path {
    let its = declared_program(CODEX).unwrap().npm.as_ref().unwrap();
    let file = its.file(System::HERE.unwrap()).unwrap();
    Path::new(file).parent().unwrap()
}

fn antigravity(version: &str) -> Vec<u8> {
    let folder = meh_testing::TestDir::new();
    write_stub_script(&folder, "antigravity", &format!("echo {version}"));
    packed(&folder)
}

pub fn packed(folder: &Path) -> Vec<u8> {
    let packer = GzEncoder::new(vec![], Compression::fast());
    let mut archive = tar::Builder::new(packer);
    archive.mode(tar::HeaderMode::Deterministic);
    archive.append_dir_all("", folder).unwrap();
    archive.into_inner().unwrap().finish().unwrap()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}
