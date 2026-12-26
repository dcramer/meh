use super::Side;
use crate::shell::{At, Shell};
use gpui_kit::*;
use meh_client::{
    files::Opened,
    said::{BlockRef, GalleryItem, Opens},
    tabs::{Key, Tab},
    views::{CHANGE, FILE, what_opens},
};
use meh_proto::{
    cards::{self, Kind},
    id::ThreadId,
};
use serde_json::{Value, json};

impl Side {
    pub fn wants_file(&mut self, written: String) {
        self.clicked = Some(written);
    }

    pub fn still_wants(&mut self, thread: ThreadId, written: &str) -> bool {
        let is_it = |clicked: &mut String| clicked == written;
        self.thread == Some(thread) && self.clicked.take_if(is_it).is_some()
    }
}

impl Shell {
    pub(super) fn that_opens(&self, what: &str, cx: &App) -> Option<String> {
        let its = what_opens(&self.hub.read(cx).index, what).map(str::to_owned);
        its.or_else(|| {
            let tried = self.tried(cx)?;
            let opens = tried.tab.as_ref()?.opens.as_deref();
            (opens == Some(what)).then(|| tried.extension.clone())
        })
    }

    fn cant_open(&mut self, what: &str, cx: &mut Context<Self>) {
        if let Some(why) = self.why_no_views(cx) {
            return self.failed("Couldn't open that", &why, cx);
        }
        let state = &self.hub.read(cx).index.state;
        let all = state.about_each();
        let removed =
            all.filter(|(id, its)| !state.shows(id) && its.opens.as_deref() == Some(what));
        let removed: Vec<_> = removed.map(|(_, its)| its.name.clone()).collect();
        for name in removed {
            let how = "Add it in Settings, under Extensions.";
            self.failed(format!("{name} was removed"), how, cx);
        }
    }

    fn open_with(&mut self, what: &str, at: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.that_opens(what, cx) else {
            return self.cant_open(what, cx);
        };
        let is_here = self.kept.panel_open && self.side.tool().as_ref() == Some(&id);
        match is_here && !at.is_null() {
            true => self.show_tool(at, window, cx),
            false => self.open_tool(&id, at, window, cx),
        }
    }

    pub(super) fn open_changes(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let at = match path {
            "" => Value::Null,
            path => json!({"change": path}),
        };
        self.open_with(CHANGE, at, window, cx);
    }

    pub fn show_file(&mut self, opened: Opened, window: &mut Window, cx: &mut Context<Self>) {
        match opened {
            Opened::Text { path, line } => {
                let at = match line {
                    Some(line) => json!({"file": path, "line": line}),
                    None => json!({"file": path}),
                };
                self.open_with(FILE, at, window, cx);
            }
            Opened::View {
                path,
                mime,
                kind: Kind::Picture,
                size,
            } => {
                self.page
                    .update(cx, |page, _| page.look_at_file(path, mime, size));
            }
            Opened::View {
                path,
                mime,
                kind,
                size,
            } => {
                self.side
                    .file_meta
                    .insert(path.clone(), (mime.clone(), size));
                self.open_tab(Tab::file(&path, kind, Some(mime)), window, cx);
            }
            Opened::Saves { .. } => {}
        }
    }

    pub fn open_gallery(
        &mut self,
        items: Vec<GalleryItem>,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        if items.len() == 1 {
            match items.into_iter().next().unwrap() {
                GalleryItem::Block { at } => self.open_block(at, window, cx),
                GalleryItem::File { path, mime, bytes } => {
                    let mime = mime
                        .or_else(|| cards::mime_of(&path).map(str::to_owned))
                        .unwrap_or_else(|| "image/png".to_owned());
                    self.side
                        .file_meta
                        .insert(path.clone(), (mime.clone(), bytes.unwrap_or(0)));
                    self.open_tab(Tab::file(&path, Kind::Picture, Some(mime)), window, cx);
                }
            }
            return;
        }
        let key = Key::Gallery(items.clone());
        if let Some(large) = self.side.larges.get(&key) {
            large.show_at(at, cx);
        } else {
            self.side.gallery_at.insert(key, at);
        }
        self.open_tab(Tab::gallery(items), window, cx);
    }

    pub fn open_from_page(
        &mut self,
        name: Opens,
        detail: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            Opens::Thread => {
                if let Ok(thread) = detail.parse() {
                    self.go(At::Thread(thread), window, cx);
                }
            }
            Opens::Changes => self.open_changes(detail, window, cx),
            Opens::Page => self.open_page(detail, window, cx),
            Opens::File => {
                if let Some(thread) = self.side.thread {
                    self.open_file(thread, detail.to_owned(), window, cx);
                }
            }
            Opens::Attachment => {
                if let Some(at) = BlockRef::read(detail) {
                    self.open_block(at, window, cx);
                }
            }
        }
    }
}
