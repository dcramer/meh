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
    #[serde(rename = "is_missing")]
    NotFound,
    #[serde(rename = "is_a_folder")]
    IsDirectory,
    #[serde(rename = "is_no_file")]
    NotRegularFile,
    #[serde(rename = "is_too_big")]
    TooLarge {
        bytes: u64,
        #[serde(rename = "most")]
        limit: u64,
    },
    #[serde(rename = "has_too_many")]
    TooManyEntries,
    #[serde(rename = "holds")]
    UnsupportedEntry {
        name: String,
    },
    Changed,
    #[serde(rename = "waits_for_rest")]
    RunnerOutdated,
    #[serde(rename = "is_a_secret")]
    SecretPath,
}

impl ExportError {
    pub fn describe(&self, path: &str) -> String {
        match self {
            Self::NotFound => format!("there's no file {path}"),
            Self::IsDirectory => format!("{path} is a folder"),
            Self::NotRegularFile => format!("{path} isn't a file"),
            Self::TooLarge { bytes, limit } => {
                let (actual, limit) = (format_bytes(*bytes), format_bytes(*limit));
                format!("{path} is {actual}, and it can be {limit} at most")
            }
            Self::TooManyEntries => format!("{path} has too many files in it"),
            Self::UnsupportedEntry { name } => {
                format!("{path} contains {name}, which is a symlink or not a regular file")
            }
            Self::Changed => format!("{path} changed while it was copied"),
            Self::RunnerOutdated => {
                "this sandbox is from before meh was updated, and can't do that \
                 yet. It works once the thread has rested for a while"
                    .to_owned()
            }
            Self::SecretPath => "a key the person gave you stays in its file".to_owned(),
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
    let resolved = resolved.map_err(|_| ExportError::NotFound)?;
    if is_procfs(&resolved) {
        return Err(ExportError::NotRegularFile);
    }
    match (resolved.is_dir(), resolved.is_file()) {
        (true, _) if allow_directory => Ok(resolved),
        (true, _) => Err(ExportError::IsDirectory),
        (_, true) => Ok(resolved),
        _ => Err(ExportError::NotRegularFile),
    }
}

pub fn read_up_to(max_bytes: u64, path: &Path) -> Result<Vec<u8>, ExportError> {
    let mut bytes_read = vec![];
    let file = File::open(path).map_err(|_| ExportError::NotFound)?;
    let bytes = file.metadata().map_or(0, |meta| meta.len());
    let total = file
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes_read);
    match total.map_err(|_| ExportError::NotRegularFile)? as u64 > max_bytes {
        true => Err(ExportError::TooLarge {
            bytes,
            limit: max_bytes,
        }),
        false => Ok(bytes_read),
    }
}
