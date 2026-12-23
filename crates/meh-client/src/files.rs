pub mod in_view;

use crate::link::Link;
use meh_link::{
    api::{
        files::{About, GetFile},
        threads::LookInFolder,
    },
    client::ClientError,
};
use meh_proto::{
    folder::{Found, Look, Place},
    id::ThreadId,
};

const LARGEST_PICTURE: u64 = 20 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    pub thread: ThreadId,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    Text { path: String, line: Option<u32> },
    Picture { path: String, mime: &'static str },
    Saves { path: String },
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

pub fn picture(path: &str) -> Option<&'static str> {
    let (_, ending) = path.rsplit_once('.')?;
    Some(match ending.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

fn opened(Place { path, line, saves }: Place) -> Opened {
    let Some(size) = saves else {
        return Opened::Text { path, line };
    };
    match picture(&path).filter(|_| size <= LARGEST_PICTURE) {
        Some(mime) => Opened::Picture { path, mime },
        None => Opened::Saves { path },
    }
}

pub async fn open(link: &Link, linked: Linked) -> Result<Opened, ClientError> {
    let Linked { thread, path } = linked;
    let look = Look::Find { link: path };
    let found = link.ask(LookInFolder { thread, look }).await?.found;
    let place = match found {
        Found::Answer(place) => serde_json::from_value::<Option<Place>>(place),
        Found::Failed(why) => return Err(ClientError::GaveUp(why)),
        Found::Gone => {
            let why = "its worktree isn't on that device any more";
            return Err(ClientError::GaveUp(why.into()));
        }
    };
    let place = place.map_err(|error| ClientError::Unreadable(error.to_string()))?;
    let gone = || ClientError::GaveUp("that file is gone".into());
    Ok(opened(place.ok_or_else(gone)?))
}

pub async fn whole(link: &Link, linked: Linked) -> Result<(About, Vec<u8>), ClientError> {
    let mut coming = link.passed(&linked.asked()).await?;
    let about = coming.about().clone();
    if about.size > LARGEST_PICTURE {
        return Err(ClientError::GaveUp("it's too big to show".into()));
    }
    let mut all = vec![];
    while let Some(more) = coming.more().await? {
        all.extend(more);
    }
    match all.len() as u64 == about.left() {
        true => Ok((about, all)),
        false => Err(ClientError::Lost),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_meh_cant_show_is_saved() {
        let place = |path: &str, saves| Place {
            path: path.into(),
            line: Some(4),
            saves,
        };
        let text = Opened::Text {
            path: "a.rs".into(),
            line: Some(4),
        };
        assert_eq!(opened(place("a.rs", None)), text);
        let picture = Opened::Picture {
            path: "/tmp/A.PNG".into(),
            mime: "image/png",
        };
        assert_eq!(opened(place("/tmp/A.PNG", Some(5))), picture);
        for (path, size) in [("a.png", LARGEST_PICTURE + 1), ("mehd-linux-x64", 5)] {
            let saves = Opened::Saves { path: path.into() };
            assert_eq!(opened(place(path, Some(size))), saves);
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
