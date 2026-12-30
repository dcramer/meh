use super::{CardEvent, HEAVY_BYTES, OpenCard, OpenCardArgs, RenderCardCtx, WebSurface, watch};
use crate::{
    app_state::AppState,
    block_viewer::{BlockViewer, BlockViewerEvent, BlockViewerHost},
    page::Page,
    shell::Shell,
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::{
    blocks,
    files::{self, Linked},
    html_frames,
    query::{USED_AT_MOST_EVERY_MS, Version, thread_version},
    tabs::Key,
    webview_inbound::{BlockRef, GalleryItem},
};
use meh_proto::{cards::Kind, event::ReplyTo, id::ThreadId, shown_item::ShownItemRef};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

struct MediaView {
    thread: ThreadId,
    key: Key,
    title: String,
    hub: Entity<AppState>,
    main_page: Entity<Page>,
    file_meta: Option<(String, u64)>,
    mime_hint: Option<String>,
    large: Option<Entity<BlockViewer>>,
    trouble: Option<String>,
    gallery_at: usize,
    in_tab: bool,
    is_shown: bool,
    seen_version: Option<Version>,
    last_refresh_at: Option<Instant>,
    pending_refresh: Option<Task<()>>,
    _watching: Vec<Subscription>,
}

impl EventEmitter<CardEvent> for MediaView {}

impl MediaView {
    fn new(
        thread: ThreadId,
        key: Key,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&args.hub, window, |this, _, window, cx| {
            this.follow_thread(window, cx);
        })
        .detach();
        let saved_at = args
            .saved
            .as_ref()
            .and_then(|v| v.get("at"))
            .and_then(Value::as_u64)
            .map(|at| at as usize);
        let initial_at = args
            .initial_at
            .as_ref()
            .and_then(Value::as_u64)
            .map(|at| at as usize);
        let gallery_at = initial_at.or(saved_at).unwrap_or(0);
        let title = args.tab.map(|tab| tab.name.clone()).unwrap_or_default();
        let mime_hint = args.tab.and_then(|tab| tab.mime.clone());
        let seen_version = Some(thread_version(&args.hub.read(cx).index, thread));
        let mut view = Self {
            thread,
            key,
            title,
            hub: args.hub,
            main_page: args.main_page,
            file_meta: args.file_meta,
            mime_hint,
            large: None,
            trouble: None,
            gallery_at,
            in_tab: args.in_tab,
            is_shown: false,
            seen_version,
            last_refresh_at: None,
            pending_refresh: None,
            _watching: vec![],
        };
        view.ensure_loaded(window, cx);
        view
    }

    fn is_live_file(&self) -> bool {
        is_live_file_key(&self.key)
    }

    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_shown = true;
        self.ensure_loaded(window, cx);
        self.follow_thread(window, cx);
    }

    fn hidden(&mut self) {
        self.is_shown = false;
        self.pending_refresh = None;
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_live_file() {
            if self.is_shown {
                self.ensure_loaded(window, cx);
            }
            return;
        }
        self.seen_version = None;
        self.last_refresh_at = None;
        self.pending_refresh = None;
        if self.is_shown {
            self.ensure_loaded(window, cx);
            self.follow_thread(window, cx);
        }
    }

    fn follow_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_shown || !self.is_live_file() {
            return;
        }
        let version = thread_version(&self.hub.read(cx).index, self.thread);
        if self.seen_version.as_ref() == Some(&version) {
            return;
        }
        if self
            .large
            .as_ref()
            .is_none_or(|large| large.read(cx).is_retryable(cx))
        {
            self.ensure_loaded(window, cx);
            if self.large.is_some() {
                self.seen_version = Some(version);
            }
            return;
        }
        let min_interval = Duration::from_millis(USED_AT_MOST_EVERY_MS);
        if let Some(last) = self.last_refresh_at {
            let elapsed = last.elapsed();
            if elapsed < min_interval {
                if self.pending_refresh.is_none() {
                    let wait = min_interval.saturating_sub(elapsed);
                    self.pending_refresh = Some(cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.pending_refresh = None;
                            this.follow_thread(window, cx);
                        });
                    }));
                }
                return;
            }
        }
        self.pending_refresh = None;
        self.seen_version = Some(version);
        self.last_refresh_at = Some(Instant::now());
        if let Some(large) = &self.large {
            large.update(cx, |large, cx| large.refresh_file(cx));
        }
    }

    fn ensure_loaded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(large) = &self.large
            && !large.read(cx).is_retryable(cx)
        {
            return;
        }
        let Some(link) = self.hub.read(cx).link.clone() else {
            return;
        };
        let host = BlockViewerHost {
            link: &link,
            thread: self.thread,
            hub: &self.hub,
            on_panel: !self.in_tab,
        };
        let large = match &self.key {
            Key::File(path) | Key::Picture(path) => {
                let (mime, size) = self.file_meta.clone().unwrap_or_else(|| {
                    let mime = self
                        .mime_hint
                        .clone()
                        .or_else(|| files::viewed_kind(path).map(|(_, mime)| mime))
                        .unwrap_or_else(|| "application/octet-stream".to_owned());
                    (mime, 0)
                });
                BlockViewer::new_file(path.clone(), mime, size, host, window, cx)
            }
            Key::Gallery(items) => BlockViewer::new_gallery(
                items.clone(),
                self.gallery_at,
                host,
                &self.main_page,
                window,
                cx,
            ),
            Key::Block { seq, index } => {
                let block = BlockRef {
                    seq: *seq,
                    index: *index,
                };
                BlockViewer::new(block, host, &self.main_page, window, cx)
            }
            _ => return,
        };
        let events = cx.subscribe_in(&large, window, |this, _, event, _, cx| match event {
            BlockViewerEvent::Wants {
                page,
                thread,
                wants,
            } => {
                if let meh_client::conversation::Wants::GalleryAt(at) = wants {
                    this.gallery_at = *at;
                    cx.notify();
                }
                cx.emit(CardEvent::PageWants {
                    page: page.clone(),
                    thread: *thread,
                    wants: wants.clone(),
                });
            }
            BlockViewerEvent::Failed(why) => {
                this.large = None;
                this.trouble = Some(sentence(why));
                cx.notify();
            }
        });
        let changed = cx.observe(&large, |_, _, cx| cx.notify());
        self.trouble = None;
        self.large = Some(large);
        self._watching = vec![events, changed];
        cx.notify();
    }

    fn show_at(&mut self, at: usize, cx: &mut Context<Self>) {
        self.gallery_at = at;
        if let Some(large) = &self.large {
            large.update(cx, |large, cx| large.show_at(at, cx));
        }
    }

    fn current_gallery_at(&self, cx: &App) -> usize {
        self.large
            .as_ref()
            .and_then(|large| large.read(cx).page.read(cx).gallery_at())
            .unwrap_or(self.gallery_at)
    }

    fn can_reopen(&self, cx: &App) -> bool {
        let Some(large) = &self.large else {
            return true;
        };
        let page = large.read(cx).page.read(cx);
        let is_html = page
            .only()
            .is_some_and(|block| matches!(Kind::of(block), Kind::Html | Kind::App));
        !is_html
    }

    fn save_button(&self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.trouble.is_some() || ctx.gateway_trouble.is_some() {
            return None;
        }
        let large = self.large.as_ref()?;
        match &self.key {
            Key::File(path) | Key::Picture(path) => {
                let is_picture =
                    large.read(cx).page.read(cx).only().map(Kind::of) == Some(Kind::Picture);
                if is_picture {
                    return None;
                }
                let linked = Linked {
                    thread: self.thread,
                    path: path.clone(),
                };
                let name = format!("Save {}", linked.name());
                Some(
                    ui::icon_button("save-file", "download", name, ctx.holes, cx)
                        .occlude()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(CardEvent::SaveFile(linked.clone()));
                        }))
                        .into_any_element(),
                )
            }
            Key::Block { seq, index } => {
                let page_entity = large.read(cx).page.clone();
                let page = page_entity.read(cx);
                let block = page.only()?;
                let can_save = !page.went_with_its_thread()
                    && Kind::of(block) != Kind::Picture
                    && blocks::saved(block).is_some();
                if !can_save {
                    return None;
                }
                let at = BlockRef {
                    seq: *seq,
                    index: *index,
                };
                let name = format!("Save {}", html_frames::file_name(block));
                Some(
                    ui::icon_button("save-file", "download", name, ctx.holes, cx)
                        .occlude()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(CardEvent::SaveBlock {
                                at,
                                page: page_entity.clone(),
                            });
                        }))
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }

    fn set_in_tab(&mut self, in_tab: bool, cx: &mut Context<Self>) {
        self.in_tab = in_tab;
        if let Some(large) = self.large.clone() {
            large.update(cx, |large, cx| large.set_on_panel(!in_tab, cx));
        }
    }

    fn render_body(&mut self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> AnyElement {
        self.set_in_tab(ctx.in_tab, cx);
        if let Some(trouble) = ctx.gateway_trouble.or(self.trouble.as_deref()) {
            return div()
                .px(px(16.))
                .child(ui::quiet(trouble.to_owned(), cx))
                .into_any_element();
        }
        let save = ctx
            .in_tab
            .then(|| self.save_button(ctx, cx))
            .flatten()
            .map(|button| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl(px(16.))
                    .pr(px(10.))
                    .pt(px(6.))
                    .pb(px(6.))
                    .child(div().flex_1())
                    .child(button)
            });
        let body = self.large.as_ref().map_or_else(
            || div().into_any_element(),
            |large| large.read(cx).render(cx),
        );
        let body = if !ctx.in_tab {
            div().size_full().pb(px(8.)).child(body).into_any_element()
        } else if save.is_none() {
            div().size_full().pt(px(10.)).child(body).into_any_element()
        } else {
            body
        };
        match save {
            Some(save) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(save)
                .child(div().flex_1().min_h_0().child(body))
                .into_any_element(),
            None => body,
        }
    }
}

pub(crate) struct MediaCard {
    entity: Entity<MediaView>,
    _watching: [Subscription; 2],
}

impl MediaCard {
    pub(crate) fn open(
        thread: ThreadId,
        key: Key,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Self> {
        args.hub.read(cx).link.as_ref()?;
        let entity = cx.new(|cx| MediaView::new(thread, key, args, window, cx));
        let _watching = watch(&entity, window, cx);
        Some(Self { entity, _watching })
    }
}

impl OpenCard for MediaCard {
    fn state(&self, cx: &App) -> Value {
        let view = self.entity.read(cx);
        if matches!(view.key, Key::Gallery(_)) {
            json!({ "at": view.current_gallery_at(cx) })
        } else {
            Value::Null
        }
    }

    fn can_reopen(&self, cx: &App) -> bool {
        self.entity.read(cx).can_reopen(cx)
    }

    fn memory_bytes(&self, cx: &App) -> usize {
        if self.entity.read(cx).large.is_some() {
            HEAVY_BYTES
        } else {
            0
        }
    }

    fn shown(&mut self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.shown(window, cx));
    }

    fn hidden(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, _| view.hidden());
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut App) {
        self.entity
            .update(cx, |view, cx| view.reconnected(window, cx));
    }

    fn set_in_tab(&mut self, in_tab: bool, cx: &mut App) {
        self.entity
            .update(cx, |view, cx| view.set_in_tab(in_tab, cx));
    }

    fn render(
        &mut self,
        ctx: &RenderCardCtx<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.entity.update(cx, |view, cx| view.render_body(ctx, cx))
    }

    fn header_action(&self, ctx: &RenderCardCtx<'_>, cx: &mut App) -> Option<AnyElement> {
        self.entity.update(cx, |view, cx| view.save_button(ctx, cx))
    }

    fn surface(&self, cx: &App) -> Option<WebSurface> {
        let view = self.entity.read(cx);
        let large = view.large.as_ref()?.read(cx);
        let names = large.page.read(cx).names();
        Some(WebSurface {
            web: large.web(cx),
            bounds: large.bounds.clone(),
            names: Some((names, Some(view.title.clone()))),
        })
    }

    fn block_page(&self, cx: &App) -> Option<Entity<Page>> {
        self.entity
            .read(cx)
            .large
            .as_ref()
            .map(|large| large.read(cx).page.clone())
    }

    fn ambient_reply(&self, cx: &App) -> Option<ReplyTo> {
        let view = self.entity.read(cx);
        match &view.key {
            Key::Block { seq, index } => {
                let name = view
                    .large
                    .as_ref()
                    .and_then(|large| {
                        large
                            .read(cx)
                            .page
                            .read(cx)
                            .only()
                            .map(html_frames::file_name)
                    })
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| view.title.clone());
                Some(ReplyTo::open_block(
                    ShownItemRef {
                        seq: *seq,
                        index: *index,
                    },
                    name,
                ))
            }
            Key::File(path) | Key::Picture(path) => {
                let name = if view.title.is_empty() {
                    files::name_of(path)
                } else {
                    view.title.clone()
                };
                Some(ReplyTo::open_file(path.clone(), name))
            }
            Key::Gallery(items) => {
                if let Some(entry) = view.large.as_ref().and_then(|large| {
                    large
                        .read(cx)
                        .page
                        .read(cx)
                        .current_gallery_entry()
                        .cloned()
                }) {
                    if let Some(path) = entry.path {
                        return Some(ReplyTo::open_file(path.clone(), files::name_of(&path)));
                    }
                    let name = html_frames::file_name(&entry.block);
                    let name = if name.is_empty() {
                        view.title.clone()
                    } else {
                        name
                    };
                    return Some(ReplyTo::open_block(
                        ShownItemRef {
                            seq: entry.at.seq,
                            index: entry.at.index,
                        },
                        name,
                    ));
                }
                match items.get(view.current_gallery_at(cx))? {
                    GalleryItem::Block { at } => Some(ReplyTo::open_block(
                        ShownItemRef {
                            seq: at.seq,
                            index: at.index,
                        },
                        view.title.clone(),
                    )),
                    GalleryItem::File { path, .. } => {
                        Some(ReplyTo::open_file(path.clone(), files::name_of(path)))
                    }
                }
            }
            _ => None,
        }
    }

    fn open_at(&mut self, at: Value, _window: &mut Window, cx: &mut App) {
        if let Some(index) = at.as_u64() {
            self.entity
                .update(cx, |view, cx| view.show_at(index as usize, cx));
        }
    }
}

fn is_live_file_key(key: &Key) -> bool {
    match key {
        Key::File(_) | Key::Picture(_) => true,
        Key::Gallery(items) => items
            .iter()
            .any(|item| matches!(item, GalleryItem::File { .. })),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn live_file_keys_include_disk_files_and_exclude_shown_block_snapshots() {
        assert!(is_live_file_key(&Key::File("report.md".into())));
        assert!(is_live_file_key(&Key::Picture("icon.png".into())));
        assert!(is_live_file_key(&Key::Gallery(vec![GalleryItem::File {
            path: "a.png".into(),
            mime: Some("image/png".into()),
            bytes: Some(10),
        }])));
        assert!(!is_live_file_key(&Key::Block { seq: 4, index: 0 }));
        assert!(!is_live_file_key(&Key::Gallery(vec![GalleryItem::Block {
            at: BlockRef { seq: 4, index: 0 },
        }])));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn open_file_tab_throttles_refreshes_on_thread_seq_and_ignores_block_snapshots() {
        use crate::{
            linux::mock_shell::{runs_in_a_window, until},
            shell::Shell,
        };
        use meh_client_mock::Scenario;
        use meh_link::api::spaces::SendToSpace;
        use meh_proto::{content::Block, id::MessageId};

        let name = "cards::media::tests::open_file_tab_throttles_refreshes_on_thread_seq_and_ignores_block_snapshots";
        runs_in_a_window(
            name,
            Scenario::Spaces,
            async |shell: Entity<Shell>, window: AnyWindowHandle, cx: &mut AsyncApp| {
                let (hub, main_page, holes, spots, space, thread, link) = cx.update(|cx| {
                    let shell = shell.read(cx);
                    let hub = shell.hub.clone();
                    let read = hub.read(cx);
                    let (&space, its) = read
                        .index
                        .spaces
                        .iter()
                        .find(|(_, its)| its.name == "Home")
                        .unwrap();
                    (
                        hub.clone(),
                        shell.page.clone(),
                        shell.holes.clone(),
                        shell.spots.clone(),
                        space,
                        its.thread_id,
                        read.link.clone().unwrap(),
                    )
                });

                let open_media = |key: Key, cx: &mut AsyncApp| {
                    window
                        .update(cx, |_, window, cx| {
                            cx.new(|cx| {
                                let args = OpenCardArgs {
                                    hub: hub.clone(),
                                    main_page: main_page.clone(),
                                    holes: holes.clone(),
                                    spots: spots.clone(),
                                    tab: None,
                                    file_meta: None,
                                    on_screen: &[],
                                    total_things: 0,
                                    saved: None,
                                    initial_at: None,
                                    quiet: false,
                                    in_tab: true,
                                };
                                let mut view = MediaView::new(thread, key, args, window, cx);
                                view.shown(window, cx);
                                view
                            })
                        })
                        .unwrap()
                };

                let file_view = open_media(Key::File("/home/dana/.meh/files/notes.md".into()), cx);
                let block_view = open_media(Key::Block { seq: 1, index: 0 }, cx);

                link.tell(SendToSpace {
                    id: MessageId::made_at(meh_client::now_ms()),
                    space,
                    content: vec![Block::text("First update")],
                    profile: None,
                    choice: None,
                    seen: None,
                    reply_to: None,
                })
                .await
                .unwrap();

                let first_seq = until(cx, "file tab refreshes on first seq advance", |cx| {
                    let file = file_view.read(cx);
                    file.last_refresh_at
                        .is_some()
                        .then(|| file.seen_version.clone())
                })
                .await;
                cx.update(|cx| {
                    let block = block_view.read(cx);
                    assert!(
                        block.last_refresh_at.is_none(),
                        "file_show block snapshot must not poll on thread.seq"
                    );
                });

                link.tell(SendToSpace {
                    id: MessageId::made_at(meh_client::now_ms() + 1),
                    space,
                    content: vec![Block::text("Second update")],
                    profile: None,
                    choice: None,
                    seen: None,
                    reply_to: None,
                })
                .await
                .unwrap();

                until(cx, "throttled advance schedules trailing refresh", |cx| {
                    file_view.read(cx).pending_refresh.is_some().then_some(())
                })
                .await;
                cx.update(|cx| {
                    assert_eq!(
                        file_view.read(cx).seen_version,
                        first_seq,
                        "throttled advance must keep seen_version behind until timer fires"
                    );
                });

                cx.update(|cx| {
                    file_view.update(cx, |view, _| view.hidden());
                    assert!(file_view.read(cx).pending_refresh.is_none());
                });

                window
                    .update(cx, |_, window, cx| {
                        file_view.update(cx, |view, cx| view.reconnected(window, cx));
                    })
                    .unwrap();
                cx.update(|cx| {
                    assert!(
                        file_view.read(cx).seen_version.is_none(),
                        "reconnecting while hidden must invalidate seen_version for next show"
                    );
                });
                window
                    .update(cx, |_, window, cx| {
                        file_view.update(cx, |view, cx| view.shown(window, cx));
                    })
                    .unwrap();
                cx.update(|cx| {
                    assert!(
                        file_view.read(cx).seen_version.is_some(),
                        "showing after hidden reconnect must refresh immediately"
                    );
                });
            },
        );
    }
}
