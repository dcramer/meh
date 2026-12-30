use super::Side;
use crate::shell::{At, Shell};
use gpui_kit::*;
use meh_client::{
    cards::CardId,
    files::{self, Opened},
    replies::ReplyDestination,
    spaces::{self, MEMORY_FILE},
    tabs::{Key, SpacePanel, Tab},
    views::{CHANGE, FILE, what_opens},
    webview_inbound::{BlockRef, GalleryItem, Opens},
};
use meh_proto::{
    cards::{self, Kind},
    event::ReplyPart,
    id::ThreadId,
};
use serde_json::{Value, json};

impl Side {
    pub fn wants_file(&mut self, written: String, in_tab: bool) {
        self.clicked = Some((written, in_tab));
    }

    pub fn still_wants(&mut self, thread: ThreadId, written: &str) -> Option<bool> {
        let is_it = |(clicked, _): &mut (String, bool)| clicked == written;
        (self.thread == Some(thread))
            .then(|| self.clicked.take_if(is_it).map(|(_, in_tab)| in_tab))
            .flatten()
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

    fn open_with(
        &mut self,
        what: &str,
        at: Value,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.that_opens(what, cx) else {
            return self.cant_open(what, cx);
        };
        self.open_tool_where(&id, at, in_tab, window, cx);
    }

    pub(crate) fn open_changes(
        &mut self,
        path: &str,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = match path {
            "" => Value::Null,
            path => json!({"change": path}),
        };
        self.open_with(CHANGE, at, in_tab, window, cx);
    }

    pub fn show_file(
        &mut self,
        opened: Opened,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match opened {
            Opened::Text { path, line } => {
                let at = match line {
                    Some(line) => json!({"file": path, "line": line}),
                    None => json!({"file": path}),
                };
                self.open_with(FILE, at, in_tab, window, cx);
            }
            Opened::View {
                path,
                mime,
                kind: Kind::Picture,
                size,
            } if !in_tab => {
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
                self.open_tab_where(Tab::file(&path, kind, Some(mime)), in_tab, window, cx);
            }
            Opened::Saves { .. } => {}
        }
    }

    pub fn open_gallery(
        &mut self,
        items: Vec<GalleryItem>,
        at: usize,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        if items.len() == 1 {
            match items.into_iter().next().unwrap() {
                GalleryItem::Block { at } => self.open_block(at, in_tab, window, cx),
                GalleryItem::File { path, mime, bytes } => {
                    let mime = mime
                        .or_else(|| cards::mime_of(&path).map(str::to_owned))
                        .unwrap_or_else(|| "image/png".to_owned());
                    self.side
                        .file_meta
                        .insert(path.clone(), (mime.clone(), bytes.unwrap_or(0)));
                    self.open_tab_where(
                        Tab::file(&path, Kind::Picture, Some(mime)),
                        in_tab,
                        window,
                        cx,
                    );
                }
            }
            return;
        }
        let key = Key::Gallery(items.clone());
        if let Some(thread) = self.side.thread {
            let id = CardId::new(thread, key.clone());
            if let Some(card) = self.cards.get_mut(&id) {
                card.open_at(json!(at), window, cx);
            } else {
                self.cards.put_saved(id, json!({ "at": at }));
            }
        }
        self.open_tab_where(Tab::gallery(items), in_tab, window, cx);
    }

    pub fn open_from_page(
        &mut self,
        name: Opens,
        detail: &str,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            Opens::Thread => {
                if let Ok(thread) = detail.parse() {
                    self.go(At::Thread(thread), window, cx);
                }
            }
            Opens::Changes => self.open_changes(detail, in_tab, window, cx),
            Opens::Page => self.open_page_where(detail, in_tab, window, cx),
            Opens::File => {
                if let Some(thread) = self.side.thread {
                    self.open_file(thread, detail.to_owned(), in_tab, window, cx);
                }
            }
            Opens::Attachment => {
                if let Some(at) = BlockRef::read(detail) {
                    self.open_block(at, in_tab, window, cx);
                }
            }
            Opens::Resource => {
                if let Some((thread, at)) = self.side.thread.zip(BlockRef::read(detail)) {
                    self.open_resource(thread, at, in_tab, window, cx);
                }
            }
            Opens::Artifact => {
                if let Ok(id) = detail.parse::<meh_proto::id::LivingArtifactId>() {
                    let tab = self
                        .hub
                        .read(cx)
                        .index
                        .living_artifacts
                        .get(&id)
                        .map(meh_client::tabs::Tab::artifact)
                        .unwrap_or_else(|| {
                            meh_client::tabs::Tab::new(
                                meh_client::tabs::Key::Artifact(id),
                                "Artifact",
                                "layout-grid",
                            )
                        });
                    self.open_tab_where(tab, in_tab, window, cx);
                }
            }
        }
    }

    pub fn open_reply_destination(
        &mut self,
        thread: ThreadId,
        destination: ReplyDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match destination {
            ReplyDestination::Message { seq, words } => {
                self.go_and_find(thread, seq, words, window, cx);
            }
            ReplyDestination::Block { at, name, icon, .. } => {
                if self.at != At::Thread(thread) {
                    self.go(At::Thread(thread), window, cx);
                }
                self.open_block_named(
                    BlockRef {
                        seq: at.seq,
                        index: at.index,
                    },
                    name.as_deref(),
                    icon.as_deref(),
                    true,
                    window,
                    cx,
                );
            }
            ReplyDestination::File { path, part, .. } => {
                if self.at != At::Thread(thread) {
                    self.go(At::Thread(thread), window, cx);
                }
                if spaces::of_thread(&self.hub.read(cx).index, thread).is_some() {
                    if path == "BRIEF.md" {
                        self.open_space_document(SpacePanel::Brief, false, true, window, cx);
                        return;
                    }
                    if path == MEMORY_FILE {
                        self.open_space_document(SpacePanel::Memory, false, true, window, cx);
                        return;
                    }
                    self.open_space_files(Some(path), true, window, cx);
                    return;
                }
                let line = match part {
                    Some(ReplyPart::Lines { from, .. }) => Some(from),
                    Some(ReplyPart::Selection { from, .. }) => from,
                    _ => None,
                };
                let is_plain_code =
                    files::viewed_kind(&path).is_none_or(|(kind, _)| matches!(kind, Kind::Code));
                let link = match line {
                    Some(line) if line > 0 && is_plain_code => {
                        format!("{path}:{line}")
                    }
                    _ => path,
                };
                self.open_file(thread, link, true, window, cx);
            }
            ReplyDestination::LivingArtifact { id, name } => {
                if self.at != At::Thread(thread) {
                    self.go(At::Thread(thread), window, cx);
                }
                let tab = self
                    .hub
                    .read(cx)
                    .index
                    .living_artifacts
                    .get(&id)
                    .map(meh_client::tabs::Tab::artifact)
                    .unwrap_or_else(|| {
                        meh_client::tabs::Tab::new(
                            meh_client::tabs::Key::Artifact(id),
                            name.as_deref().unwrap_or("Artifact"),
                            "layout-grid",
                        )
                    });
                self.open_tab_where(tab, true, window, cx);
            }
            ReplyDestination::None => {}
        }
    }
}
