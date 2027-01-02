use super::{Actor, Done, ISNT_THERE, answer_to};
use crate::{
    commands::PageOf,
    downloads, paired,
    panel::{expanded_item::ShownId, overview::news_key},
    temp_files::Handed,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_client::{
    blocks::{self, Clip},
    conversation::{Conversation, Framed},
    files::{self, Linked, Opened},
    link::Link,
    overview::Row,
    tabs::Key,
    views::FILE,
    webview_inbound::{BlockRef, GalleryItem},
};
use meh_link::client::ClientError;
use meh_proto::{
    content::Block,
    id::ThreadId,
    shown_item::{ShownItem, ShownItemRef},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io};

#[derive(Default)]
pub(super) struct Attachments {
    file_meta: BTreeMap<String, (String, u64)>,
    galleries: BTreeMap<String, (Vec<GalleryItem>, usize)>,
    gallery_seq: u64,
}

impl Attachments {
    pub(super) fn file_meta(&self, path: &str) -> (String, u64) {
        self.file_meta.get(path).cloned().unwrap_or_else(|| {
            let mime = files::viewed_kind(path)
                .map(|(_, mime)| mime)
                .unwrap_or_else(|| "application/octet-stream".to_owned());
            (mime, 0)
        })
    }

    pub(super) fn gallery(&self, id: &str) -> Option<(Vec<GalleryItem>, usize)> {
        self.galleries.get(id).cloned()
    }
}

fn frame_json(page: Framed) -> Value {
    json!({"policy": page.policy, "bytes": STANDARD.encode(page.html)})
}

fn copied(block: &Block, bytes: Vec<u8>, handed: &Handed) -> io::Result<Value> {
    Ok(match blocks::clip(block, bytes) {
        Clip::Picture { mime, bytes } => {
            json!({"heard": "copy", "mime": mime, "picture": handed.over(&bytes)?})
        }
        Clip::Text(text) => json!({"heard": "copy", "text": text}),
    })
}

impl Actor {
    pub(super) fn picture(&mut self, id: Option<u64>, linked: Linked) {
        let (turns, done) = (self.panel.takes_turns(), self.done.clone());
        let handed = self.handed.to_a_panel.clone();
        if let Some(bytes) = self.panel.picture_in_space(linked.thread, &linked.path) {
            let ear = self.ear.clone();
            self.runtime.spawn(async move {
                let picture = meh_telemetry::blocking(move || handed.over(&bytes)).await;
                let picture = picture.map_err(io::Error::other).flatten();
                let said = picture
                    .map(|picture| json!({"picture": picture}))
                    .map_err(|error| error.to_string());
                ear(answer_to(id, said).to_string());
            });
            return;
        }
        self.asking(id, |link| async move {
            let _turn = turns.acquire_owned().await;
            let whole = files::whole(&link, linked.clone()).await;
            if whole.is_err() {
                let _ = done.send(Done::PictureFailed(linked.thread, linked.path));
            }
            let bytes = whole?;
            let picture = meh_telemetry::blocking(move || handed.over(&bytes)).await;
            let picture = picture.map_err(io::Error::other).flatten();
            let picture = picture.map_err(|it| ClientError::GaveUp(it.to_string()))?;
            Ok(json!({"picture": picture}))
        });
    }

    fn page_of(&self, of: Option<&ShownId>) -> Option<&Conversation<super::ToApp>> {
        let Some(thing) = of else {
            return Some(&self.page);
        };
        let large = self.large.as_ref().filter(|large| large.is(thing));
        large.map(|large| &large.page)
    }

    pub(super) fn frame(
        &mut self,
        id: Option<u64>,
        of: Option<PageOf>,
        path: &str,
        is_doc_nav: bool,
    ) {
        let of = match &of {
            None => None,
            Some(PageOf::Thing(thing)) => Some(thing),
            Some(PageOf::Html) => {
                let found = frame_json(self.html.server().frame(path));
                return self.reply(id, Ok(found));
            }
            Some(PageOf::Artifact) => {
                let found = match self.artifact.bundle_server().serve(path, is_doc_nav) {
                    Some(resp) => json!({
                        "status": 200,
                        "mime": resp.mime,
                        "policy": resp.csp,
                        "bytes": STANDARD.encode(&resp.body),
                    }),
                    None => json!({
                        "status": 404,
                        "mime": "text/plain; charset=utf-8",
                        "policy": "default-src 'none'; sandbox",
                        "bytes": STANDARD.encode(b"Not here."),
                    }),
                };
                return self.reply(id, Ok(found));
            }
        };
        let Some(page) = self.page_of(of) else {
            return self.reply(id, Err(ISNT_THERE.into()));
        };
        let ear = self.ear.clone();
        page.serves().frame(path, move |found| {
            ear(answer_to(id, found.map(frame_json)).to_string());
        });
    }

    pub(super) fn serves(
        &mut self,
        id: Option<u64>,
        of: Option<PageOf>,
        path: &str,
        range: Option<&str>,
    ) {
        let page = match &of {
            None => self.page_of(None),
            Some(PageOf::Thing(thing)) => self.page_of(Some(thing)),
            Some(PageOf::Html | PageOf::Artifact) => None,
        };
        let Some(page) = page else {
            return self.reply(id, Err(ISNT_THERE.into()));
        };
        let (ear, handed, runtime) = (
            self.ear.clone(),
            self.handed.to_read_once.clone(),
            self.runtime.clone(),
        );
        page.serves().media_range(path, range, move |found| {
            let _here = runtime.enter();
            meh_telemetry::blocking(move || {
                let served = match found {
                    Ok(served) => match handed.over(&served.bytes) {
                        Ok(picture) => {
                            let mut payload = json!({
                                "mime": served.mime,
                                "picture": picture,
                                "status": served.status,
                                "accept_ranges": served.accept_ranges,
                            });
                            if let Some(content_range) = served.content_range {
                                payload["content_range"] = json!(content_range);
                            }
                            Ok(payload)
                        }
                        Err(error) => Err(error.to_string()),
                    },
                    Err(not_shown) => Ok(json!({"status": not_shown.status()})),
                };
                ear(answer_to(id, served).to_string());
            });
        });
    }

    pub(super) fn opens_shown(&self, thread: ThreadId, said: &str) {
        let Some(BlockRef { seq, index }) = BlockRef::read(said) else {
            return;
        };
        let event = self.page.event_at(seq).or_else(|| {
            self.large
                .as_ref()
                .and_then(|large| large.page.event_at(seq))
        });
        let at = ShownItemRef { seq, index };
        let block = event.as_ref().and_then(|it| it.kind.content().get(index));
        let row = block.map(|block| Row::thing(&ShownItem::shown(at, 0, block), str::to_owned));
        self.tell(json!({
            "heard": "open_panel",
            "thread": thread,
            "thing": ShownId::Block(at),
            "title": row.as_ref().map(|row| &row.tab.name),
            "about": row.as_ref().map(|row| &row.about),
        }));
    }

    pub(super) fn opens_gallery(&mut self, thread: ThreadId, items: Vec<GalleryItem>, at: usize) {
        if items.is_empty() {
            return;
        }
        if items.len() == 1 {
            match items.into_iter().next().unwrap() {
                GalleryItem::Block { at } => {
                    self.opens_shown(thread, &format!("{}/{}", at.seq, at.index));
                }
                GalleryItem::File { path, mime, bytes } => {
                    let mime = mime
                        .or_else(|| meh_proto::cards::mime_of(&path).map(str::to_owned))
                        .unwrap_or_else(|| "image/png".to_owned());
                    self.attachments
                        .file_meta
                        .insert(path.clone(), (mime, bytes.unwrap_or(0)));
                    self.tell(json!({
                        "heard": "open_panel",
                        "thread": thread,
                        "thing": ShownId::File(path.clone()),
                        "title": files::name_of(&path),
                        "about": meh_proto::shown_item::Kind::Picture.word(),
                    }));
                }
            }
            return;
        }
        self.attachments.gallery_seq += 1;
        let id = self.attachments.gallery_seq.to_string();
        let title = format!("{} images", items.len());
        self.attachments.galleries.insert(id.clone(), (items, at));
        self.tell(json!({
            "heard": "open_panel",
            "thread": thread,
            "thing": ShownId::Gallery(id),
            "title": title,
            "about": meh_proto::shown_item::Kind::Picture.word(),
        }));
    }

    pub(super) fn copy_block(&self, of: Option<ShownId>, at: BlockRef) {
        let page = self.page_of(of.as_ref());
        let Some((block, asked)) = page.and_then(|page| page.copies_block(at)) else {
            return;
        };
        let (done, generation, handed) = (
            self.done.clone(),
            self.operation_generation,
            self.handed.to_read_once.clone(),
        );
        self.runtime.spawn(async move {
            let bytes = asked.await;
            meh_telemetry::blocking(move || {
                let said = bytes
                    .map_err(|error| ("Couldn't copy item".to_owned(), paired::words(&error)))
                    .and_then(|bytes| {
                        copied(&block, bytes, &handed)
                            .map_err(|error| ("Couldn't copy item".to_owned(), error.to_string()))
                    });
                let _ = done.send(Done::Copied(generation, said));
            });
        });
    }

    pub(super) fn copy_file(&self, of: Option<ShownId>, path: String) {
        let page = self.page_of(of.as_ref());
        let Some((block, asked)) = page.and_then(|page| page.copies_file(path)) else {
            return;
        };
        let (done, generation, handed) = (
            self.done.clone(),
            self.operation_generation,
            self.handed.to_read_once.clone(),
        );
        self.runtime.spawn(async move {
            let bytes = asked.await;
            meh_telemetry::blocking(move || {
                let said = bytes
                    .map_err(|error| ("Couldn't copy item".to_owned(), paired::words(&error)))
                    .and_then(|bytes| {
                        copied(&block, bytes, &handed)
                            .map_err(|error| ("Couldn't copy item".to_owned(), error.to_string()))
                    });
                let _ = done.send(Done::Copied(generation, said));
            });
        });
    }

    pub(super) fn save_block(&mut self, of: Option<ShownId>, at: BlockRef) {
        let page = self.page_of(of.as_ref());
        let Some((name, asked)) = page.and_then(|page| page.saves_block(at)) else {
            return;
        };
        let (folder, done, generation) = (
            self.savings.a_folder(),
            self.done.clone(),
            self.gateway_generation,
        );
        self.runtime.spawn(async move {
            let kept = match asked.await {
                Ok(bytes) => downloads::keeps(folder, &name, &bytes).map_err(|it| it.to_string()),
                Err(error) => Err(paired::words(&error)),
            };
            let kept = kept.map_err(|why| (format!("Couldn't save {name}"), why));
            let _ = done.send(Done::KeptBlock(generation, kept));
        });
    }

    pub(super) fn opens_file(&mut self, link: &Link, linked: Linked) {
        self.open_seq += 1;
        let (link, done, generation, open_seq) = (
            link.clone(),
            self.done.clone(),
            self.operation_generation,
            self.open_seq,
        );
        self.runtime.spawn(async move {
            let (thread, name) = (linked.thread, files::name_in(&linked.path));
            let opened = files::open(&link, linked).await;
            let opened =
                opened.map_err(|error| (format!("Couldn't open {name}"), error.to_string()));
            let _ = done.send(Done::Opened(generation, open_seq, thread, opened));
        });
    }

    pub(super) fn opens_listed_file(&mut self, linked: Linked) {
        let Linked { thread, path } = linked;
        if let Some(listed) = self.board.index.threads.get(&thread) {
            let key = news_key(listed, &Key::File(path.clone()));
            self.sees(thread, &key);
        }
        if meh_client::attachments::picture(&path).is_some() {
            let picture = GalleryItem::File {
                path,
                mime: None,
                bytes: None,
            };
            self.opens_gallery(thread, vec![picture], 0);
        } else if let Some(link) = self.board.link.clone() {
            self.opens_file(&link, Linked { thread, path });
        }
    }

    pub(super) fn opens_resource(&mut self, link: &Link, thread: ThreadId, at: BlockRef) {
        self.open_seq += 1;
        let (link, done, generation, open_seq) = (
            link.clone(),
            self.done.clone(),
            self.operation_generation,
            self.open_seq,
        );
        self.runtime.spawn(async move {
            let opened = files::open_resource(&link, thread, at.seq, at.index).await;
            let opened = opened
                .map_err(|error| ("Couldn't open that resource".to_owned(), error.to_string()));
            let _ = done.send(Done::Opened(generation, open_seq, thread, opened));
        });
    }

    pub(super) fn opened(&mut self, thread: ThreadId, opened: Opened) {
        let at = match opened {
            Opened::Saves { path } => {
                if let Err(why) = self.saves(Linked { thread, path }) {
                    self.toast_cant(&why);
                }
                return;
            }
            Opened::View {
                path,
                mime,
                kind: meh_proto::cards::Kind::Picture,
                size,
            } => {
                if self.page.thread() == Some(thread) {
                    self.page.look_at_file(path, mime, size);
                }
                return;
            }
            Opened::View {
                path,
                mime,
                kind,
                size,
            } => {
                if self.page.thread() == Some(thread) {
                    self.attachments
                        .file_meta
                        .insert(path.clone(), (mime, size));
                    self.tell(json!({
                        "heard": "open_panel",
                        "thread": thread,
                        "thing": ShownId::File(path.clone()),
                        "title": files::name_of(&path),
                        "about": kind.thing().word(),
                    }));
                }
                return;
            }
            Opened::Text {
                path,
                line: Some(line),
            } => json!({FILE: path, "line": line}),
            Opened::Text { path, line: None } => json!({FILE: path}),
        };
        if self.page.thread() == Some(thread) {
            self.opens_panel(thread, FILE, Some(&at), None);
        }
    }

    pub(super) fn saves(&mut self, linked: Linked) -> Result<(), String> {
        let link = self.board.link.as_ref().ok_or("This phone isn't paired")?;
        let done = self.done.clone();
        let tell = move |id, went| drop(done.send(Done::Went(id, went)));
        self.savings.starts(&self.runtime, link, linked, tell)?;
        self.tell(self.savings.said());
        Ok(())
    }

    pub(super) fn hand_over_saved(&mut self) {
        if self.is_locked() || self.shut_out.is_shut_out() {
            return;
        }
        for save in self.savings.hands_over() {
            self.tell(save);
        }
    }
}
