use crate::{
    files::{Linked, safe},
    link::{Following, Link, Patience},
    words,
};
use meh_link::{
    api::{ErrorCode, files::GetFile},
    client::ClientError,
};
use std::{
    fs::File,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::mpsc::UnboundedSender, time::Instant};

const GIVES_UP_AFTER: Duration = Duration::from_secs(2 * 60);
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

struct Part {
    path: PathBuf,
    file: Arc<File>,
    at: u64,
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn unwritten(error: &io::Error) -> ClientError {
    ClientError::GaveUp(match error.kind() {
        io::ErrorKind::StorageFull => "this disk is full".to_owned(),
        io::ErrorKind::PermissionDenied => "that folder doesn't allow it".to_owned(),
        _ => error.to_string(),
    })
}

async fn on_disk<T: Send + 'static>(
    does: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    meh_telemetry::blocking(does)
        .await
        .map_err(io::Error::other)?
}

impl Part {
    async fn beside(to: &Path) -> io::Result<Self> {
        let name = format!(".meh-{:x}.part", rand::random::<u64>());
        let path = to.with_file_name(name);
        on_disk(move || {
            let file = File::create_new(&path)?.into();
            Ok(Self { path, file, at: 0 })
        })
        .await
    }

    async fn starts_over(&mut self) -> io::Result<()> {
        let path = self.path.clone();
        self.file = on_disk(move || File::create(path)).await?.into();
        self.at = 0;
        Ok(())
    }

    async fn takes(&mut self, more: Vec<u8>) -> io::Result<()> {
        let (file, size) = (self.file.clone(), more.len() as u64);
        on_disk(move || (&*file).write_all(&more)).await?;
        self.at += size;
        Ok(())
    }

    async fn becomes(self, to: &Path) -> io::Result<()> {
        let (file, path, to) = (self.file.clone(), self.path.clone(), to.to_owned());
        on_disk(move || {
            file.sync_all()?;
            std::fs::rename(path, to)
        })
        .await
    }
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
    let (got, all) = (words::bytes(bytes), words::bytes(of));
    let unit = |words: &str| words.rsplit_once(' ').map(|(_, unit)| unit.to_owned());
    match got.rsplit_once(' ') {
        Some((number, its)) if unit(&all).as_deref() == Some(its) => format!("{number} of {all}"),
        _ => format!("{got} of {all}"),
    }
}

struct Saves<'a> {
    link: &'a Link,
    asked: GetFile,
    part: Part,
    name: String,
    out: &'a UnboundedSender<Went>,
    told: Option<Instant>,
    has_begun: bool,
}

impl Saves<'_> {
    fn tell(&mut self, of: u64) {
        let is_soon = self.told.is_some_and(|told| told.elapsed() < TELLS_EVERY);
        if is_soon && self.part.at < of {
            return;
        }
        self.told = Some(Instant::now());
        let bytes = self.part.at;
        let _ = self.out.send(Went::Got { bytes, of });
    }

    async fn goes_on(&mut self) -> Result<(), ClientError> {
        self.asked.from = self.part.at;
        let mut coming = self.link.passed(&self.asked).await?;
        let about = coming.about().clone();
        self.has_begun = true;
        if about.from != self.part.at {
            let anew = self.part.starts_over().await;
            anew.map_err(|error| unwritten(&error))?;
        }
        if about.from != self.part.at {
            let why = "it came from the middle of the file";
            return Err(ClientError::Unreadable(why.into()));
        }
        self.name = safe(&about.name);
        self.asked.mark = about.mark;
        self.tell(about.size);
        while self.part.at < about.size {
            let Some(more) = coming.more().await? else {
                return Err(ClientError::Lost);
            };
            let took = self.part.takes(more).await;
            took.map_err(|error| unwritten(&error))?;
            self.tell(about.size);
        }
        Ok(())
    }
}

fn is_worth_waiting(error: &ClientError, has_begun: bool) -> bool {
    let is_busy = matches!(
        error,
        ClientError::Refused {
            code: ErrorCode::TooSlow | ErrorCode::Busy,
            ..
        }
    );
    is_busy || (has_begun && error.is_no_answer())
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
    let mut its = Saves {
        link,
        asked: linked.asked(),
        part: part.map_err(|error| unwritten(&error))?,
        name: linked.name(),
        out,
        told: None,
        has_begun: false,
    };
    let mut patience = Patience::of_an_app();
    let mut gives_up = Instant::now() + GIVES_UP_AFTER;
    loop {
        let had = its.part.at;
        let Err(error) = its.goes_on().await else {
            break;
        };
        if !is_worth_waiting(&error, its.has_begun) {
            return Err(error);
        }
        if its.part.at > had {
            patience.connected();
            gives_up = Instant::now() + GIVES_UP_AFTER;
        } else if Instant::now() >= gives_up {
            return Err(error);
        }
        link.waits(&mut patience).await;
    }
    let Saves { part, name, .. } = its;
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
        let folder = meh_testing::Folder::new();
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

    #[test]
    fn it_waits_for_what_began_or_is_busy_but_says_at_once_that_a_device_is_off() {
        let refused = |code| ClientError::Refused {
            code,
            message: String::new(),
        };
        assert!(is_worth_waiting(&refused(ErrorCode::TooSlow), false));
        assert!(!is_worth_waiting(&refused(ErrorCode::Offline), false));
        assert!(is_worth_waiting(&refused(ErrorCode::Offline), true));
        assert!(is_worth_waiting(&ClientError::Lost, true));
        assert!(!is_worth_waiting(&refused(ErrorCode::Gone), true));
    }
}
