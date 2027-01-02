pub mod view_files;

use crate::link::Link;
use meh_link::{
    api::{
        files::GetFile,
        threads::{LookInFolder, OpenResource},
    },
    client::ClientError,
};
use meh_proto::{
    cards::{self, Kind},
    folder::{Found, Look, Place},
    id::ThreadId,
};

pub const LARGEST_VIEWED: u64 = 20 * 1024 * 1024;
pub const LARGEST_STREAMED: u64 = 512 * 1024 * 1024;
pub const LARGEST_WORDS: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    pub thread: ThreadId,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    Text {
        path: String,
        line: Option<u32>,
    },
    View {
        path: String,
        mime: String,
        kind: Kind,
        size: u64,
    },
    Saves {
        path: String,
    },
}

impl Linked {
    pub fn name(&self) -> String {
        name_of(&self.path)
    }

    pub fn asked(&self) -> GetFile {
        GetFile {
            thread: self.thread,
            link: self.path.clone(),
            from: 0,
            mark: String::new(),
            len: None,
        }
    }
}

pub fn name_of(path: &str) -> String {
    let last = path.rsplit(['/', '\\']).find(|part| !part.is_empty());
    safe(last.unwrap_or_default())
}

pub fn name_in(link: &str) -> String {
    let last = link.rsplit(['/', '\\']).next().unwrap_or(link);
    name_of(last.split([':', '#']).next().unwrap_or(last))
}

pub fn safe(name: &str) -> String {
    let cant_be = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    let name = name.replace(cant_be, "-");
    let name = name.trim_start_matches('.').trim_end_matches(['.', ' ']);
    match name {
        "" => "file".to_owned(),
        name => name.to_owned(),
    }
}

pub fn viewed_kind(path: &str) -> Option<(Kind, String)> {
    let mime = cards::mime_of(path)?;
    let kind = Kind::of_file(mime, path, false);
    (!matches!(kind, Kind::File | Kind::Link)).then(|| (kind, mime.to_owned()))
}

pub fn size_limit(kind: Kind) -> u64 {
    if kind.is_text() {
        LARGEST_WORDS
    } else if kind.is_streamed() {
        LARGEST_STREAMED
    } else {
        LARGEST_VIEWED
    }
}

fn default_mime(kind: Kind) -> &'static str {
    match kind {
        Kind::Prose => "text/markdown",
        Kind::Mermaid => "text/vnd.mermaid",
        Kind::Table => "text/csv",
        Kind::Chart => "application/vnd.meh.chart+json",
        Kind::Diff => "text/x-diff",
        Kind::Data => "application/json",
        Kind::Html => "text/html",
        Kind::Code => "text/plain",
        _ => "application/octet-stream",
    }
}

fn opened(
    Place {
        path,
        line,
        saves,
        mime,
    }: Place,
) -> Opened {
    let is_words = saves.is_none();
    let known = mime.or_else(|| cards::mime_of(&path).map(str::to_owned));
    let kind = match &known {
        Some(mime) => Kind::of_file(mime, &path, is_words),
        None if is_words => Kind::of_file("text/plain", &path, true),
        None => Kind::File,
    };
    if is_words && (line.is_some() || kind == Kind::Code) {
        return Opened::Text { path, line };
    }
    if !matches!(kind, Kind::File | Kind::Link) {
        let size = saves.unwrap_or(0);
        if size <= size_limit(kind) {
            let mime = known.unwrap_or_else(|| default_mime(kind).to_owned());
            return Opened::View {
                path,
                mime,
                kind,
                size,
            };
        }
    }
    Opened::Saves { path }
}

pub async fn open(link: &Link, linked: Linked) -> Result<Opened, ClientError> {
    let Linked { thread, path } = linked;
    let look = Look::Find { link: path };
    let found = link.ask(LookInFolder { thread, look }).await?.found;
    let place = match found {
        Found::Answer(place) => serde_json::from_value::<Option<Place>>(place),
        Found::Failed(why) => return Err(ClientError::GaveUp(why)),
        Found::Gone => {
            let why = "the worktree is no longer on that device";
            return Err(ClientError::GaveUp(why.into()));
        }
    };
    let place = place.map_err(|error| ClientError::Unreadable(error.to_string()))?;
    let gone = || ClientError::GaveUp("that file no longer exists".into());
    Ok(opened(place.ok_or_else(gone)?))
}

pub async fn open_resource(
    link: &Link,
    thread: ThreadId,
    seq: u64,
    index: usize,
) -> Result<Opened, ClientError> {
    #[expect(clippy::disallowed_methods, reason = "it only opens it")]
    let place = link.tell(OpenResource { thread, seq, index }).await?;
    Ok(opened(place))
}

pub async fn whole(link: &Link, linked: Linked) -> Result<Vec<u8>, ClientError> {
    let mut coming = link.passed(&linked.asked()).await?;
    let about = coming.about().clone();
    if about.size > LARGEST_VIEWED {
        return Err(ClientError::GaveUp("it's too big to show".into()));
    }
    let mut all = vec![];
    while let Some(more) = coming.more().await? {
        all.extend(more);
    }
    match all.len() as u64 == about.left() {
        true => Ok(all),
        false => Err(ClientError::Lost),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_open_with_their_matching_viewer_or_save_when_unsupported() {
        let place = |path: &str, line, saves, mime: Option<&str>| Place {
            path: path.into(),
            line,
            saves,
            mime: mime.map(str::to_owned),
        };
        assert_eq!(
            opened(place("a.rs", Some(4), None, None)),
            Opened::Text {
                path: "a.rs".into(),
                line: Some(4),
            }
        );
        assert_eq!(
            opened(place("notes.md", Some(12), None, Some("text/markdown"))),
            Opened::Text {
                path: "notes.md".into(),
                line: Some(12),
            }
        );
        assert_eq!(
            opened(place("notes.md", None, None, None)),
            Opened::View {
                path: "notes.md".into(),
                mime: "text/markdown".into(),
                kind: Kind::Prose,
                size: 0,
            }
        );
        assert_eq!(
            opened(place("report.html", None, None, None)),
            Opened::View {
                path: "report.html".into(),
                mime: "text/html".into(),
                kind: Kind::Html,
                size: 0,
            }
        );
        assert_eq!(
            opened(place("/tmp/A.PNG", None, Some(5), None)),
            Opened::View {
                path: "/tmp/A.PNG".into(),
                mime: "image/png".into(),
                kind: Kind::Picture,
                size: 5,
            }
        );
        assert_eq!(
            opened(place("/tmp/pawn.glb", None, Some(44_000), None)),
            Opened::View {
                path: "/tmp/pawn.glb".into(),
                mime: "model/gltf-binary".into(),
                kind: Kind::Model,
                size: 44_000,
            }
        );
        assert_eq!(
            opened(place("/tmp/clip.wav", None, Some(1024), None)),
            Opened::View {
                path: "/tmp/clip.wav".into(),
                mime: "audio/wav".into(),
                kind: Kind::Sound,
                size: 1024,
            }
        );
        assert_eq!(
            opened(place(
                "/tmp/trailer.mp4",
                None,
                Some(80 * 1024 * 1024),
                None
            )),
            Opened::View {
                path: "/tmp/trailer.mp4".into(),
                mime: "video/mp4".into(),
                kind: Kind::Video,
                size: 80 * 1024 * 1024,
            }
        );
        assert_eq!(
            opened(place("logo.svg", None, None, None)),
            Opened::View {
                path: "logo.svg".into(),
                mime: "image/svg+xml".into(),
                kind: Kind::Picture,
                size: 0,
            }
        );
        assert_eq!(
            opened(place("data.csv", None, Some(LARGEST_WORDS), None)),
            Opened::View {
                path: "data.csv".into(),
                mime: "text/csv".into(),
                kind: Kind::Table,
                size: LARGEST_WORDS,
            }
        );
        for (path, size) in [
            ("a.png", LARGEST_VIEWED + 1),
            ("pawn.glb", LARGEST_VIEWED + 1),
            ("trailer.mp4", LARGEST_STREAMED + 1),
            ("track.wav", LARGEST_STREAMED + 1),
            ("data.csv", LARGEST_WORDS + 1),
            ("mehd-linux-x64", 5),
            ("archive.zip", 5),
        ] {
            let saves = Opened::Saves { path: path.into() };
            assert_eq!(opened(place(path, None, Some(size), None)), saves, "{path}");
        }
    }

    #[test]
    fn a_name_from_elsewhere_stays_in_the_folder_it_is_saved_in() {
        for (path, name) in [
            ("/tmp/mehd-linux-x64", "mehd-linux-x64"),
            ("C:\\out\\a.zip", "a.zip"),
            ("a/..", "file"),
            ("", "file"),
            ("/x/.env", "env"),
            ("/x/a: b?.txt", "a- b-.txt"),
        ] {
            assert_eq!(name_of(path), name, "{path}");
        }
        for link in ["/x/a.rs:4", "a.rs#L4-L8", "C:\\x\\a.rs", "a.rs"] {
            assert_eq!(name_in(link), "a.rs", "{link}");
        }
    }
}
