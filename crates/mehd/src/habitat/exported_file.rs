use meh_daemon_common::temp_dir::TempDir;
use meh_link::byte_size::format_bytes;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

const MAX_APP_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ExportLimits {
    pub allow_directory: bool,
    pub max_bytes: u64,
    pub home: Option<PathBuf>,
    pub files_root: Option<PathBuf>,
    pub sandbox_sign_ins: Option<PathBuf>,
    pub artifact_folders: Vec<String>,
}

impl ExportLimits {
    pub const APP: Self = Self {
        allow_directory: true,
        max_bytes: MAX_APP_BYTES,
        home: None,
        files_root: None,
        sandbox_sign_ins: None,
        artifact_folders: Vec::new(),
    };

    pub const fn file(max_bytes: u64) -> Self {
        Self {
            allow_directory: false,
            max_bytes,
            home: None,
            files_root: None,
            sandbox_sign_ins: None,
            artifact_folders: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub struct ExportedFile {
    path: PathBuf,
    temp_copy: Option<TempDir>,
}

impl ExportedFile {
    pub fn in_place(path: PathBuf) -> Self {
        Self {
            path,
            temp_copy: None,
        }
    }

    pub fn copied(path: PathBuf, within: TempDir) -> Self {
        Self {
            path,
            temp_copy: Some(within),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_copy(&self) -> bool {
        self.temp_copy.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportError {
    IsMissing,
    IsAFolder,
    IsNoFile,
    IsTooBig { bytes: u64, most: u64 },
    HasTooMany,
    Holds { name: String },
    Changed,
    WaitsForRest,
    IsASecret,
}

impl ExportError {
    pub fn describe(&self, path: &str) -> String {
        match self {
            Self::IsMissing => format!("there's no file {path}"),
            Self::IsAFolder => format!("{path} is a folder"),
            Self::IsNoFile => format!("{path} isn't a file"),
            Self::IsTooBig { bytes, most } => {
                let (actual, limit) = (format_bytes(*bytes), format_bytes(*most));
                format!("{path} is {actual}, and it can be {limit} at most")
            }
            Self::HasTooMany => format!("{path} has too many files in it"),
            Self::Holds { name } => {
                format!("{path} has {name} in it, which is a link or no plain file")
            }
            Self::Changed => format!("{path} changed while it was copied"),
            Self::WaitsForRest => "this sandbox is from before meh was updated, and can't do that \
                 yet. It works once the thread has rested for a while"
                .to_owned(),
            Self::IsASecret => "a key the person gave you stays in its file".to_owned(),
        }
    }
}

pub fn is_procfs(path: &Path) -> bool {
    cfg!(target_os = "linux") && path.starts_with("/proc")
}

pub fn expand_home(home: Option<&Path>, given: &str) -> PathBuf {
    let rest = given
        .strip_prefix("~/")
        .or_else(|| given.strip_prefix("~\\"));
    match (rest, home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ if given == "~" => home.map_or_else(|| PathBuf::from(given), Path::to_path_buf),
        _ => PathBuf::from(given),
    }
}

pub fn resolve_path(
    root: &Path,
    path: &str,
    allow_directory: bool,
) -> Result<PathBuf, ExportError> {
    let home = std::env::home_dir();
    resolve_path_with_home(root, home.as_deref(), path, allow_directory)
}

pub fn resolve_path_with_home(
    root: &Path,
    home: Option<&Path>,
    path: &str,
    allow_directory: bool,
) -> Result<PathBuf, ExportError> {
    let path = expand_home(home, path);
    let resolved = root.join(path).canonicalize();
    let resolved = resolved.map_err(|_| ExportError::IsMissing)?;
    if is_procfs(&resolved) {
        return Err(ExportError::IsNoFile);
    }
    match (resolved.is_dir(), resolved.is_file()) {
        (true, _) if allow_directory => Ok(resolved),
        (true, _) => Err(ExportError::IsAFolder),
        (_, true) => Ok(resolved),
        _ => Err(ExportError::IsNoFile),
    }
}

pub fn read_up_to(most: u64, path: &Path) -> Result<Vec<u8>, ExportError> {
    let mut bytes_read = vec![];
    let file = File::open(path).map_err(|_| ExportError::IsMissing)?;
    let bytes = file.metadata().map_or(0, |meta| meta.len());
    let total = file
        .take(most.saturating_add(1))
        .read_to_end(&mut bytes_read);
    match total.map_err(|_| ExportError::IsNoFile)? as u64 > most {
        true => Err(ExportError::IsTooBig { bytes, most }),
        false => Ok(bytes_read),
    }
}
