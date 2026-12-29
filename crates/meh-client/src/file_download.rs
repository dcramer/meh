use crate::{
    chunked_download::{Part, bring, unwritten},
    files::{Linked, safe},
    formatting,
    link::{Following, Link},
};
use meh_link::client::ClientError;
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::mpsc::UnboundedSender, time::Instant};

const TELLS_EVERY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum To {
    File(PathBuf),
    Folder(PathBuf),
}

#[derive(Debug)]
pub enum Went {
    Got { bytes: u64, of: u64 },
    Saved(PathBuf),
    Failed(ClientError),
}

fn free(folder: &Path, name: &str) -> PathBuf {
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, format!(".{ending}")),
        _ => (name, String::new()),
    };
    let numbered = (1..).map(|at| format!("{stem} ({at}){ending}"));
    let mut names = std::iter::once(name.to_owned()).chain(numbered);
    let is_free = |name: String| Some(folder.join(name)).filter(|path| !path.exists());
    names.find_map(is_free).expect("numbers don't run out")
}

pub fn write(to: &To, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let to = match to {
        To::File(path) => path.clone(),
        To::Folder(folder) => {
            std::fs::create_dir_all(folder)?;
            free(folder, &safe(name))
        }
    };
    std::fs::write(&to, bytes)?;
    Ok(to)
}

pub fn part(bytes: u64, of: u64) -> f32 {
    if of == 0 {
        return 0.;
    }
    bytes as f32 / of as f32
}

pub fn so_far(bytes: u64, of: u64) -> String {
    if of == 0 {
        return "Waiting".to_owned();
    }
    let (got, all) = (formatting::bytes(bytes), formatting::bytes(of));
    let unit = |words: &str| words.rsplit_once(' ').map(|(_, unit)| unit.to_owned());
    match got.rsplit_once(' ') {
        Some((number, its)) if unit(&all).as_deref() == Some(its) => format!("{number} of {all}"),
        _ => format!("{got} of {all}"),
    }
}

async fn save(
    link: &Link,
    linked: &Linked,
    to: &To,
    out: &UnboundedSender<Went>,
) -> Result<PathBuf, ClientError> {
    let beside = match to {
        To::File(path) => path.clone(),
        To::Folder(folder) => {
            let made = tokio::fs::create_dir_all(folder).await;
            made.map_err(|error| unwritten(&error))?;
            folder.join("file")
        }
    };
    let part = Part::beside(&beside).await;
    let mut part = part.map_err(|error| unwritten(&error))?;
    let mut told: Option<Instant> = None;
    let mut tell = |bytes, of| {
        let is_soon = told.is_some_and(|told| told.elapsed() < TELLS_EVERY);
        if !is_soon || bytes == of {
            told = Some(Instant::now());
            let _ = out.send(Went::Got { bytes, of });
        }
    };
    let name = bring(link, linked.asked(), &mut part, &mut tell)
        .await?
        .name;
    let name = match name.is_empty() {
        true => linked.name(),
        false => safe(&name),
    };
    let to = match to {
        To::File(path) => path.clone(),
        To::Folder(folder) => free(folder, &name),
    };
    let became = part.becomes(&to).await;
    became.map_err(|error| unwritten(&error))?;
    Ok(to)
}

impl Link {
    pub fn save(&self, linked: Linked, to: To) -> Following<Went> {
        let link = self.clone();
        self.following(|out| async move {
            let went = save(&link, &linked, &to, &out).await;
            let _ = out.send(went.map_or_else(Went::Failed, Went::Saved));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_thats_taken_gets_a_number() {
        let folder = meh_testing::TestDir::new();
        assert_eq!(free(&folder, "a.zip"), folder.join("a.zip"));
        for taken in ["a.zip", "a (1).zip", "mehd", ".env"] {
            std::fs::write(folder.join(taken), "").unwrap();
        }
        assert_eq!(free(&folder, "a.zip"), folder.join("a (2).zip"));
        assert_eq!(free(&folder, "mehd"), folder.join("mehd (1)"));
        assert_eq!(free(&folder, ".env"), folder.join(".env (1)"));
    }

    #[test]
    fn how_far_it_is_names_a_unit_once() {
        assert_eq!(so_far(31_000_000, 93_000_000), "31 of 93 MB");
        assert_eq!(so_far(31_000, 93_000_000), "31 KB of 93 MB");
        assert_eq!(so_far(0, 500), "0 of 500 bytes");
        assert_eq!((so_far(0, 0).as_str(), part(0, 0)), ("Waiting", 0.));
    }
}
