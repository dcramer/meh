use super::Stores;
use crate::{
    chunked_download::{Part, bring, unwritten},
    link::Link,
    local::collections::Picture,
};
use meh_link::{
    api::{
        ErrorCode,
        files::About,
        threads::{GetBlob, GetVersion, Version},
    },
    client::ClientError,
    icons::sum_of,
};
use meh_proto::id::{BlobId, ThreadId};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::{
    sync::{Mutex as Turn, watch},
    task::AbortHandle,
};

const LEFT_AT_MOST: usize = 4;
const LIGHT: &str = "~light";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Which {
    pub thread: ThreadId,
    pub blob: BlobId,
    pub mark: Option<Mark>,
    pub is_light: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mark([u8; 32]);

impl Mark {
    pub fn read(text: &str) -> Option<Self> {
        let is_one = text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        let byte = |at: usize| u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok();
        let mut bytes = [0; 32];
        for (at, its) in bytes.iter_mut().enumerate() {
            *its = is_one.then(|| byte(at))??;
        }
        Some(Self(bytes))
    }
}

impl Mark {
    pub fn is_of(self, bytes: &[u8]) -> bool {
        sum_of(bytes) == self.to_string()
    }
}

impl std::fmt::Display for Mark {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl Which {
    pub fn key(&self) -> (ThreadId, String) {
        let name = match self.mark {
            Some(mark) => mark.to_string(),
            None => self.blob.to_string(),
        };
        let name = match self.is_light {
            true => format!("{name}{LIGHT}"),
            false => name,
        };
        (self.thread, name)
    }

    pub fn original(self) -> Self {
        Self {
            is_light: false,
            ..self
        }
    }

    pub fn light(self) -> Self {
        Self {
            is_light: true,
            ..self
        }
    }

    pub fn read(path: &str) -> Option<Self> {
        let mut parts = path.split('/');
        let (thread, blob) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        Some(Self {
            thread,
            blob,
            mark: parts.next().and_then(Mark::read),
            is_light: false,
        })
    }
}

#[derive(Clone, Debug)]
pub enum Now {
    Asked,
    Comes { bytes: u64, of: u64 },
    Here(Arc<Picture>),
    Failed(Arc<ClientError>),
}

struct Download {
    now: watch::Sender<Now>,
    part: Arc<Turn<Option<Part>>>,
    works: Option<AbortHandle>,
    holders: usize,
}

impl Default for Download {
    fn default() -> Self {
        Self {
            now: watch::Sender::new(Now::Asked),
            part: Arc::default(),
            works: None,
            holders: 0,
        }
    }
}

type Key = (ThreadId, String);

#[derive(Default)]
struct All {
    downloads: HashMap<Key, Download>,
    left: VecDeque<Key>,
}

#[derive(Clone, Default)]
pub struct Downloads(Arc<Mutex<All>>);

pub struct Holds {
    pub now: watch::Receiver<Now>,
    key: Key,
    downloads: Downloads,
}

impl Drop for Holds {
    fn drop(&mut self) {
        self.downloads.lets_go(&self.key);
    }
}

impl Holds {
    pub async fn whole(mut self) -> Result<Picture, ClientError> {
        loop {
            let now = self.now.borrow_and_update().clone();
            match now {
                Now::Here(picture) => return Ok((*picture).clone()),
                Now::Failed(error) => return Err((*error).clone()),
                Now::Asked | Now::Comes { .. } => {}
            }
            self.now.changed().await.map_err(|_| ClientError::Lost)?;
        }
    }
}

impl Downloads {
    fn lock(&self) -> MutexGuard<'_, All> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn here(&self, key: &Key) -> Option<Arc<Picture>> {
        let all = self.lock();
        let now = all.downloads.get(key)?.now.borrow();
        match &*now {
            Now::Here(picture) => Some(picture.clone()),
            _ => None,
        }
    }

    pub fn hold(&self, link: &Link, which: Which, kept: Stores, folder: PathBuf) -> Holds {
        let key = which.key();
        let mut all = self.lock();
        all.left.retain(|left| *left != key);
        let its = all.downloads.entry(key.clone()).or_default();
        its.holders += 1;
        let has_failed = matches!(&*its.now.borrow(), Now::Failed(_));
        if its.works.is_none() || has_failed {
            its.now.send_replace(Now::Asked);
            let (now, part) = (its.now.clone(), its.part.clone());
            let (link_of, key) = (link.clone(), key.clone());
            its.works = Some(link.starts(async move {
                let mut part = part.lock().await;
                let came = whole(&link_of, which, &kept, &key, folder, &mut part, &now).await;
                if came.is_ok() {
                    *part = None;
                }
                now.send_replace(match came {
                    Ok(picture) => Now::Here(picture),
                    Err(error) => Now::Failed(Arc::new(error)),
                });
            }));
        }
        Holds {
            now: its.now.subscribe(),
            key,
            downloads: self.clone(),
        }
    }

    pub fn again(&self, key: &Key) {
        if let Some(its) = self.lock().downloads.get_mut(key)
            && let Some(works) = its.works.take()
        {
            works.abort();
        }
    }

    fn lets_go(&self, key: &Key) {
        let mut all = self.lock();
        let Some(its) = all.downloads.get_mut(key) else {
            return;
        };
        its.holders -= 1;
        if its.holders > 0 {
            return;
        }
        let is_here = matches!(&*its.now.borrow(), Now::Here(_));
        if let Some(works) = its.works.take() {
            works.abort();
        }
        if is_here {
            all.downloads.remove(key);
            return;
        }
        all.left.push_back(key.clone());
        if all.left.len() > LEFT_AT_MOST
            && let Some(oldest) = all.left.pop_front()
        {
            all.downloads.remove(&oldest);
        }
    }
}

async fn whole(
    link: &Link,
    which: Which,
    kept: &Stores,
    key: &Key,
    folder: PathBuf,
    part: &mut Option<Part>,
    now: &watch::Sender<Now>,
) -> Result<Arc<Picture>, ClientError> {
    if let Some(kept) = kept.whole(which) {
        return Ok(Arc::new(kept));
    }
    let part = match part {
        Some(part) => part,
        None => {
            let made = tokio::fs::create_dir_all(&folder).await;
            made.map_err(|error| unwritten(&error))?;
            let new = Part::beside(&folder.join("picture")).await;
            part.insert(new.map_err(|error| unwritten(&error))?)
        }
    };
    let bytes = part.so_far();
    now.send_replace(Now::Comes { bytes, of: 0 });
    let mut tell = |bytes, of| {
        now.send_replace(Now::Comes { bytes, of });
    };
    let about = asks(link, which, part, &mut tell).await?;
    let bytes = part.bytes().await.map_err(|error| unwritten(&error))?;
    let sent = which.mark.filter(|_| about.is_original);
    let marks = [
        sent.map(|mark| mark.to_string()),
        Some(about.mark).filter(|mark| !mark.is_empty()),
    ];
    let sum = sum_of(&bytes);
    if marks.into_iter().flatten().any(|mark| mark != sum) {
        let anew = part.starts_over().await;
        anew.map_err(|error| unwritten(&error))?;
        return Err(ClientError::Unreadable("it isn't what was sent".into()));
    }
    let mime = about.mime;
    let picture = Picture { mime, bytes };
    let key = match about.is_original {
        true => &which.original().key(),
        false => key,
    };
    kept.pictures.put(key, picture.clone());
    kept.pictures.written().await;
    Ok(Arc::new(picture))
}

async fn asks(
    link: &Link,
    which: Which,
    part: &mut Part,
    tell: &mut impl FnMut(u64, u64),
) -> Result<About, ClientError> {
    let Which { thread, blob, .. } = which;
    let (from, mark) = (0, String::new());
    if which.is_light {
        let light = GetVersion {
            thread,
            blob,
            version: Version::Light,
            from,
            mark: mark.clone(),
        };
        let came = bring(link, light, part, tell).await;
        if !matches!(&came, Err(why) if doesnt_know_it(why)) {
            return came;
        }
    }
    let asked = GetBlob {
        thread,
        blob,
        from,
        mark,
    };
    let about = bring(link, asked, part, tell).await?;
    Ok(About {
        is_original: true,
        ..about
    })
}

fn doesnt_know_it(why: &ClientError) -> bool {
    matches!(
        why,
        ClientError::OlderGateway { .. }
            | ClientError::Refused {
                code: ErrorCode::UnknownRequest,
                ..
            }
    )
}
