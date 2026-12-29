use crate::{
    files::{self, Linked},
    link::{Following, Link},
    local::collections::Picture,
    now_ms,
    thread_cache::Now,
};
use meh_link::{api::files::UNKNOWN_KIND, client::ClientError};
use meh_proto::{
    cards,
    content::Block,
    id::{BlobId, ThreadId},
};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::Instant,
};
use tokio::sync::watch;

pub const LINKED: &str = "/file/";
const MOST_CACHED: usize = 16;
const MOST_CACHE_BYTES: usize = 64 * 1024 * 1024;

type Key = (ThreadId, String);

struct Entry {
    now: watch::Sender<Now>,
    _work: Option<Following<()>>,
    bytes: usize,
}

#[derive(Default)]
pub struct LinkedFiles {
    entries: HashMap<Key, Entry>,
    order: VecDeque<Key>,
    ids: HashMap<BlobId, (Linked, Option<String>)>,
    by_key: HashMap<Key, BlobId>,
}

impl LinkedFiles {
    pub fn register(&mut self, linked: Linked, mime: Option<String>) -> BlobId {
        let key = (linked.thread, linked.path.clone());
        if let Some(&id) = self.by_key.get(&key) {
            if let Some(mime) = mime
                && let Some((_, kept)) = self.ids.get_mut(&id)
            {
                *kept = Some(mime);
            }
            return id;
        }
        let id = BlobId::made_at(now_ms());
        self.ids.insert(id, (linked, mime));
        self.by_key.insert(key, id);
        id
    }

    pub fn by_id(&self, id: BlobId) -> Option<Linked> {
        self.ids.get(&id).map(|(linked, _)| linked.clone())
    }

    pub fn mime_of(&self, id: BlobId) -> Option<String> {
        self.ids.get(&id).and_then(|(_, mime)| mime.clone())
    }

    pub fn hold(&mut self, link: &Link, linked: Linked, again: bool) -> watch::Receiver<Now> {
        let key = (linked.thread, linked.path.clone());
        if !again
            && let Some(entry) = self.entries.get(&key)
            && !matches!(&*entry.now.borrow(), Now::Failed(_))
        {
            return entry.now.subscribe();
        }
        self.entries.remove(&key);
        self.order.retain(|its| its != &key);
        self.evict();
        let (tx, rx) = watch::channel(Now::Asked);
        let sender = tx.clone();
        let asked = link.clone();
        let its = linked.clone();
        let _work = link.following(|_| async move {
            let done = fetch(&asked, &its, &sender).await;
            let _ = sender.send(match done {
                Ok(picture) => Now::Here(Arc::new(picture)),
                Err(error) => Now::Failed(Arc::new(error)),
            });
        });
        let entry = Entry {
            now: tx,
            _work: Some(_work),
            bytes: 0,
        };
        self.entries.insert(key.clone(), entry);
        self.order.push_back(key);
        rx
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.ids.clear();
        self.by_key.clear();
    }

    fn evict(&mut self) {
        let mut total = 0_usize;
        for entry in self.entries.values_mut() {
            if let Now::Here(picture) = &*entry.now.borrow() {
                entry.bytes = picture.bytes.len();
            }
            total = total.saturating_add(entry.bytes);
        }
        let mut i = 0;
        while (self.entries.len() >= MOST_CACHED || total > MOST_CACHE_BYTES)
            && i < self.order.len()
        {
            let key = &self.order[i];
            let is_done = self
                .entries
                .get(key)
                .is_none_or(|entry| matches!(&*entry.now.borrow(), Now::Here(_) | Now::Failed(_)));
            if !is_done {
                i += 1;
                continue;
            }
            let key = self.order.remove(i).unwrap();
            if let Some(removed) = self.entries.remove(&key) {
                total = total.saturating_sub(removed.bytes);
            }
        }
    }
}

pub async fn wait_for(mut rx: watch::Receiver<Now>) -> Result<Picture, ClientError> {
    loop {
        let now = rx.borrow_and_update().clone();
        match now {
            Now::Here(picture) => return Ok((*picture).clone()),
            Now::Failed(error) => return Err((*error).clone()),
            Now::Asked | Now::Comes { .. } => {}
        }
        if rx.changed().await.is_err() {
            return Err(ClientError::Lost);
        }
    }
}

async fn fetch(
    link: &Link,
    linked: &Linked,
    tx: &watch::Sender<Now>,
) -> Result<Picture, ClientError> {
    let mut coming = link.passed(&linked.asked()).await?;
    let started = Instant::now();
    let about = coming.about().clone();
    let mime = match about.mime.as_str() {
        "" | UNKNOWN_KIND => cards::mime_of(&linked.path)
            .unwrap_or(UNKNOWN_KIND)
            .to_owned(),
        mime => mime.to_owned(),
    };
    let limit = files::size_limit(cards::Kind::of_file(&mime, &linked.path, false))
        .min(MOST_CACHE_BYTES as u64);
    if about.size > limit {
        return Err(ClientError::GaveUp("it's too big to show".into()));
    }
    let of = about.size;
    let mut bytes = Vec::with_capacity(about.left().min(limit) as usize);
    while let Some(more) = coming.more().await? {
        bytes.extend(more);
        if bytes.len() as u64 > limit {
            return Err(ClientError::GaveUp("it's too big to show".into()));
        }
        let _ = tx.send(Now::Comes {
            bytes: bytes.len() as u64,
            of,
        });
    }
    if bytes.len() as u64 != about.left() {
        return Err(ClientError::Lost);
    }
    link.bandwidth()
        .record(linked.thread, bytes.len() as u64, started.elapsed());
    Ok(Picture { mime, bytes })
}

pub fn parse_url(path: &str) -> Option<Linked> {
    let rest = path.strip_prefix(LINKED)?;
    let (thread, encoded) = rest.split_once('/')?;
    let thread = thread.parse().ok()?;
    let decoded = percent_decode(encoded)?;
    (!decoded.is_empty()).then_some(Linked {
        thread,
        path: decoded,
    })
}

pub fn file_uri(path: &str) -> String {
    if path.starts_with("file:") {
        return path.to_owned();
    }
    let mut uri = String::from("file://");
    if !path.starts_with('/') {
        uri.push('/');
    }
    for byte in path.bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if keep {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

pub fn shown_path(block: &Block) -> Option<String> {
    match block {
        Block::Image {
            name: Some(name), ..
        } if !name.is_empty() => Some(name.clone()),
        Block::Resource { uri, .. } => {
            let rest = uri.strip_prefix("meh://shown/")?;
            let decoded = percent_decode(rest)?;
            (!decoded.is_empty()).then_some(decoded)
        }
        _ => None,
    }
}

pub(super) fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex(*bytes.get(i + 1)?)?;
            let lo = hex(*bytes.get(i + 2)?)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_file_urls_round_trip_with_spaces_and_unicode() {
        let thread = ThreadId::made_at(7);
        let url = format!("/file/{thread}/%2Ftmp%2Fmy%20files%2Fcaf%C3%A9.glb");
        let parsed = parse_url(&url).unwrap();
        assert_eq!(parsed.thread, thread);
        assert_eq!(parsed.path, "/tmp/my files/café.glb");
        assert_eq!(parse_url("/file/not-an-id/a.png"), None);
        assert_eq!(parse_url("/blob/x/y"), None);
        assert_eq!(file_uri("/tmp/a b.glb"), "file:///tmp/a%20b.glb");
        assert_eq!(file_uri("src/a.png"), "file:///src/a.png");
    }

    #[tokio::test]
    async fn eviction_keeps_in_flight_downloads_and_dropped_senders_fail() {
        let mut files = LinkedFiles::default();
        let thread = ThreadId::made_at(1);
        let (_, rx_gone) = watch::channel::<Now>(Now::Asked);
        assert!(matches!(wait_for(rx_gone).await, Err(ClientError::Lost)));

        let make = |now: Now| {
            let (tx, _rx) = watch::channel(now);
            Entry {
                now: tx,
                _work: None,
                bytes: 0,
            }
        };
        let active = (thread, "active.glb".to_owned());
        files.entries.insert(active.clone(), make(Now::Asked));
        files.order.push_back(active.clone());
        for i in 0..MOST_CACHED {
            let key = (thread, format!("done-{i}.png"));
            let done = Now::Here(Arc::new(Picture {
                mime: "image/png".into(),
                bytes: vec![1, 2, 3],
            }));
            files.entries.insert(key.clone(), make(done));
            files.order.push_back(key);
        }
        files.evict();
        assert!(files.entries.contains_key(&active));
        assert!(
            !files
                .entries
                .contains_key(&(thread, "done-0.png".to_owned()))
        );
    }
}
