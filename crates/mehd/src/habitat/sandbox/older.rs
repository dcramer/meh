use super::{carried::Stops, instance::Sandbox, requests::SandboxAction};
use crate::habitat::exported_file::{ExportError, ExportLimits, read_up_to, resolve_path};
use meh_link::pairing::Bytes;
use serde::{Deserialize, Serialize};
use std::path::Path;

const LARGEST: u64 = 40 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refused {
    #[serde(rename = "is_missing")]
    Missing,
    #[serde(rename = "is_a_folder")]
    Folder,
    #[serde(rename = "is_no_file")]
    NoFile,
    #[serde(rename = "is_too_big")]
    TooBig,
}

pub fn read_file_in(root: &Path, given: &str) -> Result<Bytes, Refused> {
    let read = resolve_path(root, given, false).and_then(|path| read_up_to(LARGEST, &path));
    read.map(Bytes).map_err(|why| match why {
        ExportError::IsAFolder => Refused::Folder,
        ExportError::IsNoFile => Refused::NoFile,
        ExportError::IsTooBig { .. } => Refused::TooBig,
        _ => Refused::Missing,
    })
}

pub async fn take_out(
    from: &Sandbox,
    file: String,
    limits: ExportLimits,
) -> Result<Vec<u8>, Stops> {
    let taken: Result<Bytes, Refused> = from.request(SandboxAction::TakeOut { file }).await?;
    let Bytes(taken) = taken.map_err(|why| match why {
        Refused::Missing => ExportError::IsMissing,
        Refused::NoFile => ExportError::IsNoFile,
        Refused::Folder if !limits.allow_directory => ExportError::IsAFolder,
        Refused::Folder | Refused::TooBig => ExportError::WaitsForRest,
    })?;
    let (bytes, most) = (taken.len() as u64, limits.max_bytes);
    match bytes > most {
        true => Err(ExportError::IsTooBig { bytes, most }.into()),
        false => Ok(taken),
    }
}
