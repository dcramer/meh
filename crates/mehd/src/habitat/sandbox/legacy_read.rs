use crate::habitat::exported_file::{ExportError, read_up_to, resolve_path};
use meh_link::pairing::Bytes;
use serde::{Deserialize, Serialize};
use std::path::Path;

const MAX_LEGACY_READ_BYTES: u64 = 40 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LegacyReadError {
    #[serde(rename = "is_missing")]
    NotFound,
    #[serde(rename = "is_a_folder")]
    IsDirectory,
    #[serde(rename = "is_no_file")]
    NotRegularFile,
    #[serde(rename = "is_too_big")]
    TooLarge,
}

pub fn read_file_in(root: &Path, given: &str) -> Result<Bytes, LegacyReadError> {
    let read =
        resolve_path(root, given, false).and_then(|path| read_up_to(MAX_LEGACY_READ_BYTES, &path));
    read.map(Bytes).map_err(|why| match why {
        ExportError::IsDirectory => LegacyReadError::IsDirectory,
        ExportError::NotRegularFile => LegacyReadError::NotRegularFile,
        ExportError::TooLarge { .. } => LegacyReadError::TooLarge,
        _ => LegacyReadError::NotFound,
    })
}
