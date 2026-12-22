use super::{asked::Inside, carried::Stops, lives::Sandbox};
use crate::habitat::taken::{NotTaken, Wants, find, read_up_to};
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
    let read = find(root, given, false).and_then(|path| read_up_to(LARGEST, &path));
    read.map(Bytes).map_err(|why| match why {
        NotTaken::IsAFolder => Refused::Folder,
        NotTaken::IsNoFile => Refused::NoFile,
        NotTaken::IsTooBig { .. } => Refused::TooBig,
        _ => Refused::Missing,
    })
}

pub async fn take_out(from: &Sandbox, file: String, wants: Wants) -> Result<Vec<u8>, Stops> {
    let taken: Result<Bytes, Refused> = from.inside(Inside::TakeOut { file }).await?;
    let Bytes(taken) = taken.map_err(|why| match why {
        Refused::Missing => NotTaken::IsMissing,
        Refused::NoFile => NotTaken::IsNoFile,
        Refused::Folder if !wants.may_be_a_folder => NotTaken::IsAFolder,
        Refused::Folder | Refused::TooBig => NotTaken::WaitsForRest,
    })?;
    let (bytes, most) = (taken.len() as u64, wants.most_bytes);
    match bytes > most {
        true => Err(NotTaken::IsTooBig { bytes, most }.into()),
        false => Ok(taken),
    }
}
