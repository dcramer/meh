use crate::{
    app_state::AppState,
    cards::CardEvent,
    panel::{AROUND, image_format, layout, reply_menu},
    theme::{MONO, look},
    ui::{self, MarkdownReader},
};
use gpui_kit::{
    base::{ElementExt as _, SelectableText, TextSelection, TextSelectionHandle},
    *,
};
use meh_client::{
    formatting,
    query::{Fresh, LiveQuery, Shows},
    spaces::{file_parent, file_within, files_in_order, offline_files_note},
};
use meh_link::{
    api::{
        Index,
        spaces::{GetSpaceFiles, SpaceEntry, SpaceFiles},
    },
    icons::sum_of,
};
use meh_proto::id::{SpaceId, ThreadId};
use serde_json::{Value, json};
use std::{rc::Rc, sync::Arc};

fn entry_icon_and_size(entry: &SpaceEntry) -> (&'static str, String) {
    match entry.is_folder {
        true => ("folder", String::new()),
        false => ("file-text", formatting::bytes(entry.bytes)),
    }
}

fn files_note(index: &Index, space: SpaceId, is_up_to_date: bool, is: Fresh) -> Option<String> {
    if matches!(is, Fresh::Failed(_))
        && let Some(note) = offline_files_note(index, space, is_up_to_date)
    {
        return Some(note);
    }
    is.note()
}

struct ParsedFileMarkdown {
    key: String,
    source: String,
    reader: MarkdownReader,
    _watching: Subscription,
}

pub(super) struct FilesView {
    thread: ThreadId,
    space: SpaceId,
    hub: Entity<AppState>,
    path: String,
    target_lines: Option<(u32, u32)>,
    scrolled_to_target: bool,
    live: Option<LiveQuery<GetSpaceFiles>>,
    picture: Option<(String, Arc<Image>)>,
    markdown: Option<ParsedFileMarkdown>,
    text_selection: Option<(String, TextSelectionHandle, Subscription)>,
    scroll: ScrollHandle,
}

fn parse_target_lines(value: Option<&Value>) -> Option<(u32, u32)> {
    let from = value?.get("line")?.as_u64()? as u32;
    if from == 0 {
        return None;
    }
    let to = value
        .and_then(|it| it.get("to")?.as_u64())
        .map(|to| (to as u32).max(from))
        .unwrap_or(from);
    Some((from, to))
}

impl EventEmitter<CardEvent> for FilesView {}

impl FilesView {
    pub(super) fn new(
        thread: ThreadId,
        space: SpaceId,
        hub: Entity<AppState>,
        saved: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        cx.on_release(|view, cx| view.clear_picture(cx)).detach();
        let path = saved.and_then(|it| it.get("path")?.as_str());
        let target_lines = parse_target_lines(saved);
        Self {
            thread,
            space,
            hub,
            path: path.unwrap_or_default().to_owned(),
            target_lines,
            scrolled_to_target: false,
            live: None,
            picture: None,
            markdown: None,
            text_selection: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn open_file_path(&self) -> Option<String> {
        if self.path.is_empty() {
            return None;
        }
        let Shows::Here { answer, .. } = self.live.as_ref()?.now() else {
            return None;
        };
        matches!(&*answer, SpaceFiles::File { .. }).then(|| self.path.clone())
    }

    pub(super) fn reply_path(&self) -> Option<String> {
        self.open_file_path().map(|path| format!("files/{path}"))
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn current_path(&self) -> &str {
        &self.path
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn target_lines(&self) -> Option<(u32, u32)> {
        self.target_lines
    }

    pub(super) fn saved_state(&self) -> Value {
        match self.path.is_empty() {
            true => Value::Null,
            false => json!({ "path": self.path }),
        }
    }

    fn query(&self) -> GetSpaceFiles {
        GetSpaceFiles {
            space: self.space,
            path: self.path.clone(),
        }
    }

    pub(super) fn shown(&mut self, cx: &mut Context<Self>) {
        self.live = Some(self.hub.read(cx).board.shows(self.query()));
        cx.notify();
    }

    fn clear_picture(&mut self, cx: &mut App) {
        if let Some((_, image)) = self.picture.take() {
            image.release_asset(cx);
        }
    }

    pub(super) fn hidden(&mut self, cx: &mut Context<Self>) {
        self.live = None;
        self.clear_picture(cx);
        self.text_selection = None;
    }

    pub(super) fn asks_again(&self) {
        if let Some(live) = &self.live {
            live.asks_again();
        }
    }

    pub(super) fn open_path_at(
        &mut self,
        path: String,
        target_lines: Option<(u32, u32)>,
        cx: &mut Context<Self>,
    ) {
        if self.path == path && self.live.is_some() {
            if target_lines.is_some() || self.target_lines != target_lines {
                self.target_lines = target_lines;
                self.scrolled_to_target = false;
                cx.notify();
            }
            return;
        }
        self.path = path;
        self.target_lines = target_lines;
        self.scrolled_to_target = false;
        self.clear_picture(cx);
        self.markdown = None;
        self.text_selection = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        if self.live.is_some() {
            self.shown(cx);
        } else {
            cx.notify();
        }
    }

    fn goes_to(&mut self, path: String, cx: &mut Context<Self>) {
        self.path = path;
        self.target_lines = None;
        self.scrolled_to_target = false;
        self.clear_picture(cx);
        self.markdown = None;
        self.text_selection = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.shown(cx);
    }

    fn render_up(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let above = file_parent(&self.path)?.to_owned();
        let look = look(cx);
        Some(
            ui::list_row_button("space-files-up", "Back".to_owned(), cx)
                .items_center()
                .h(px(32.))
                .child(ui::icon("arrow-left").text_color(look.quiet))
                .child(ui::row_detail(self.path.clone(), &look))
                .on_click(cx.listener(move |view, _, _, cx| view.goes_to(above.clone(), cx)))
                .into_any_element(),
        )
    }

    fn render_entry(&self, entry: &SpaceEntry, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let path = file_within(&self.path, &entry.name);
        let (icon, about) = entry_icon_and_size(entry);
        ui::list_row_button(
            SharedString::from(format!("space-file-{path}")),
            entry.name.clone(),
            cx,
        )
        .items_center()
        .h(px(32.))
        .child(ui::icon(icon).text_color(look.quiet))
        .child(ui::row_name(entry.name.clone()))
        .child(ui::row_detail(about, &look))
        .child(ui::row_note(
            formatting::ago(entry.changed_ms, meh_client::now_ms()),
            &look,
        ))
        .on_click(cx.listener(move |view, _, _, cx| view.goes_to(path.clone(), cx)))
        .into_any_element()
    }

    fn render_file(
        &mut self,
        bytes: &[u8],
        hash: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(format) = image_format(bytes) {
            self.markdown = None;
            self.text_selection = None;
            let key = match hash.is_empty() {
                true => sum_of(bytes),
                false => hash.to_owned(),
            };
            let is_here = self.picture.as_ref().is_some_and(|(sum, _)| *sum == key);
            if !is_here {
                self.clear_picture(cx);
                let image = Arc::new(Image::from_bytes(format, bytes.to_vec()));
                image.claim_asset(cx);
                self.picture = Some((key, image));
            }
            let picture = self.picture.as_ref().map(|(_, image)| {
                img(ImageSource::Image(image.clone()))
                    .max_w_full()
                    .object_fit(ObjectFit::Contain)
            });
            return div().children(picture).into_any_element();
        }
        self.clear_picture(cx);
        match std::str::from_utf8(bytes) {
            Ok("") => {
                self.markdown = None;
                self.text_selection = None;
                ui::quiet("There's nothing in it", cx).into_any_element()
            }
            Ok(text) if !text.contains('\0') && reply_menu::is_markdown_path(&self.path) => {
                self.text_selection = None;
                let key = match hash.is_empty() {
                    true => format!("{}:{}", self.path, sum_of(bytes)),
                    false => format!("{}:{hash}", self.path),
                };
                match &mut self.markdown {
                    Some(parsed) if parsed.key == key && parsed.source == text => {}
                    Some(parsed) => {
                        parsed.reader.set_text(text, cx);
                        (parsed.key, parsed.source) = (key, text.to_owned());
                    }
                    None => {
                        let reader = MarkdownReader::new(text, cx);
                        let watching = cx.observe(&reader.view, |_, _, cx| cx.notify());
                        self.markdown = Some(ParsedFileMarkdown {
                            key,
                            source: text.to_owned(),
                            reader,
                            _watching: watching,
                        });
                    }
                }
                let parsed = self.markdown.as_ref().unwrap();
                if let Some((from, _)) = self.target_lines
                    && !self.scrolled_to_target
                {
                    self.scrolled_to_target = true;
                    parsed.reader.scroll_to_line(from, cx);
                }
                let link_entity = cx.weak_entity();
                let follow = move |url: &str, _: &mut Window, cx: &mut App| {
                    let url = url.to_owned();
                    let _ = link_entity.update(cx, |_, cx| cx.emit(CardEvent::OpenLink(url)));
                };
                let ground = Some(look(cx).raise_2);
                let rendered = parsed.reader.render(px(AROUND), ground, cx, follow);
                let parsed_view = parsed.reader.view.clone();
                let source = parsed.source.clone();
                let path = format!("files/{}", self.path);
                let thread = self.thread;
                let entity = cx.entity();
                rendered
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        let (selected, source_range) = {
                            let state = parsed_view.read(cx);
                            (state.selected_text(), state.selected_source_range())
                        };
                        let Some((reply_to, copy)) = reply_menu::build_markdown_reply(
                            &path,
                            &source,
                            &selected,
                            source_range,
                        ) else {
                            return;
                        };
                        window.prevent_default();
                        cx.stop_propagation();
                        let reply_entity = entity.clone();
                        let copy_entity = entity.clone();
                        let lines = reply_menu::menu_lines(
                            reply_to,
                            copy,
                            move |reply_to, _, cx| {
                                reply_entity.update(cx, |_, cx| {
                                    cx.emit(CardEvent::ReplyTo { thread, reply_to });
                                });
                            },
                            move |text, _, cx| {
                                copy_entity.update(cx, |_, cx| {
                                    cx.emit(CardEvent::Copy(text));
                                });
                            },
                        );
                        entity.update(cx, |_, cx| {
                            cx.emit(CardEvent::ShowMenu {
                                title: "",
                                at: event.position,
                                lines,
                            });
                        });
                    })
                    .into_any_element()
            }
            Ok(text) if !text.contains('\0') => {
                self.markdown = None;
                let key = match hash.is_empty() {
                    true => format!("{}:{}", self.path, sum_of(bytes)),
                    false => format!("{}:{hash}", self.path),
                };
                let is_same = self
                    .text_selection
                    .as_ref()
                    .is_some_and(|(cached, ..)| *cached == key);
                if !is_same {
                    let handle = TextSelectionHandle::new(text.to_owned(), cx);
                    let refresh = handle.refresh_window_on_change(window, cx);
                    self.text_selection = Some((key, handle, refresh));
                }
                let handle = self.text_selection.as_ref().unwrap().1.clone();
                let look = look(cx);
                let raw_text = Rc::new(text.to_owned());
                let path = Rc::new(format!("files/{}", self.path));
                let thread = self.thread;
                let entity = cx.entity();
                let menu_handle = handle.clone();
                if let Some((from, _)) = self.target_lines
                    && !self.scrolled_to_target
                {
                    self.scrolled_to_target = true;
                    self.scroll
                        .set_offset(point(px(0.), px(-((from.saturating_sub(1) as f32) * 20.))));
                }
                div()
                    .font_family(MONO)
                    .text_size(ui::text::NOTE)
                    .line_height(px(20.))
                    .text_color(look.text)
                    .child(SelectableText::with_handle(
                        "space-file-text",
                        handle,
                        text.to_owned(),
                    ))
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        let selected = if menu_handle.snapshot(cx).is_some()
                            || menu_handle.has_local_selection(cx)
                        {
                            TextSelection::selected_text(window, cx)
                        } else {
                            String::new()
                        };
                        let refs: Vec<&str> = raw_text.lines().collect();
                        let Some((reply_to, copy)) =
                            reply_menu::build_code_reply(&path, &refs, &selected, None)
                        else {
                            return;
                        };
                        window.prevent_default();
                        cx.stop_propagation();
                        let reply_entity = entity.clone();
                        let copy_entity = entity.clone();
                        let lines = reply_menu::menu_lines(
                            reply_to,
                            copy,
                            move |reply_to, _, cx| {
                                reply_entity.update(cx, |_, cx| {
                                    cx.emit(CardEvent::ReplyTo { thread, reply_to });
                                });
                            },
                            move |text, _, cx| {
                                copy_entity.update(cx, |_, cx| {
                                    cx.emit(CardEvent::Copy(text));
                                });
                            },
                        );
                        entity.update(cx, |_, cx| {
                            cx.emit(CardEvent::ShowMenu {
                                title: "",
                                at: event.position,
                                lines,
                            });
                        });
                    })
                    .contain_text_selection("space-file-sel")
                    .into_any_element()
            }
            _ => {
                self.markdown = None;
                self.text_selection = None;
                let size = formatting::bytes(bytes.len() as u64);
                ui::quiet(format!("It can't be shown here. It's {size}."), cx).into_any_element()
            }
        }
    }

    pub(super) fn render_body(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let now = self.live.as_ref().map(LiveQuery::now);
        let mut lines = vec![];
        lines.extend(self.render_up(cx));
        let note = now.as_ref().and_then(|now| {
            let hub = self.hub.read(cx);
            files_note(&hub.index, self.space, hub.is_up_to_date(), now.is())
        });
        lines.extend(note.map(|note| layout::aligned_note(ui::quiet(note, cx))));
        match &now {
            Some(Shows::Here { answer, .. }) => match &**answer {
                SpaceFiles::Folder { entries } if entries.is_empty() => {
                    self.clear_picture(cx);
                    let nothing = "Nothing is in it yet. Its agent keeps its files here.";
                    lines.push(layout::aligned_note(ui::quiet(nothing, cx)));
                }
                SpaceFiles::Folder { entries } => {
                    self.clear_picture(cx);
                    for entry in files_in_order(entries) {
                        lines.push(self.render_entry(entry, cx));
                    }
                }
                SpaceFiles::File {
                    bytes,
                    content_hash,
                    ..
                } => {
                    let file = self.render_file(&bytes.0, content_hash, window, cx);
                    if self.markdown.is_some() {
                        return reading_frame(lines, file);
                    }
                    lines.push(
                        div()
                            .px(px(ui::LIST_ROW_SIDES))
                            .pt(px(layout::ITEM_GAP))
                            .pb(px(8.))
                            .child(file)
                            .into_any_element(),
                    );
                }
            },
            Some(Shows::NotYet { is_slow: true } | Shows::Before { is_slow: true, .. }) => {
                lines.push(layout::aligned_note(ui::busy("Loading", cx)));
            }
            _ => {}
        }
        let rows = div()
            .flex()
            .flex_col()
            .px(px(AROUND - ui::LIST_ROW_SIDES))
            .pt(px(layout::TOP_INSET))
            .pb(px(AROUND))
            .text_size(ui::text::CONTROL)
            .children(lines);
        ui::vertical_scroll("space-files", &self.scroll, rows)
            .size_full()
            .into_any_element()
    }
}

fn reading_frame(above: Vec<AnyElement>, reader: AnyElement) -> AnyElement {
    let above = div()
        .flex_none()
        .px(px(AROUND - ui::LIST_ROW_SIDES))
        .children(above);
    let reader = div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .pl(px(AROUND))
        .pt(px(layout::ITEM_GAP))
        .child(reader);
    div()
        .size_full()
        .flex()
        .flex_col()
        .pt(px(layout::TOP_INSET))
        .pb(px(AROUND))
        .text_size(ui::text::CONTROL)
        .child(above)
        .child(reader)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{keys::DeviceKey, pairing::DeviceKind, shared::Device};
    use meh_proto::id::{DeviceId, ThreadId};
    use std::prelude::v1::test;

    #[test]
    fn cached_files_use_the_timestamp_as_given() {
        let when = Fresh::AsOf("As of 5 minutes ago".into());
        let note = files_note(&Index::default(), SpaceId::made_at(1), false, when);
        assert_eq!(note.as_deref(), Some("As of 5 minutes ago."));
    }

    #[test]
    fn files_name_the_offline_computer_only_with_a_live_gateway() {
        let mut index = Index::default();
        let (space, owner) = (SpaceId::made_at(1), DeviceId::made_at(2));
        let key = DeviceKey::generate().public();
        let device = Device::new("atlas".into(), DeviceKind::Computer, key);
        index.state.devices.insert(owner, device);
        let its = json!({
            "name": "Launch",
            "thread_id": ThreadId::made_at(3),
            "owner_device_id": owner,
        });
        index
            .spaces
            .insert(space, serde_json::from_value(its).unwrap());
        let failed = || Fresh::Failed("The gateway is offline.".into());
        assert_eq!(
            files_note(&index, space, true, failed()).as_deref(),
            Some("atlas is offline. Its files show once it's back.")
        );
        assert_eq!(
            files_note(&index, space, false, failed()).as_deref(),
            Some("The gateway is offline.")
        );
        index.workers.entry(owner).or_default().online = true;
        let missing = Fresh::Failed("That file is gone.".into());
        assert_eq!(
            files_note(&index, space, true, missing).as_deref(),
            Some("That file is gone.")
        );
    }

    #[expect(clippy::disallowed_methods, reason = "it checks the request itself")]
    #[cfg(target_os = "linux")]
    #[test]
    fn open_space_files_view_refreshes_text_and_invalidates_overwritten_image() {
        use crate::{
            linux::mock_shell::{runs_in_a_window, until},
            shell::Shell,
        };
        use meh_client_mock::Scenario;
        use meh_link::{
            api::spaces::{PutSpaceFile, SendToSpace},
            pairing::Bytes,
        };
        use meh_proto::{content::Block, id::MessageId};

        fn solid_png(rgba: [u8; 4]) -> Vec<u8> {
            use image::{ImageEncoder as _, codecs::png::PngEncoder};
            let mut out = Vec::new();
            PngEncoder::new(&mut out)
                .write_image(&rgba, 1, 1, image::ExtendedColorType::Rgba8)
                .unwrap();
            out
        }

        let name = "cards::space::files::tests::open_space_files_view_refreshes_text_and_invalidates_overwritten_image";
        runs_in_a_window(
            name,
            Scenario::Spaces,
            async |shell: Entity<Shell>, window: AnyWindowHandle, cx: &mut AsyncApp| {
                let hub = cx.update(|cx| shell.read(cx).hub.clone());
                let (space, thread, link) = cx.update(|cx| {
                    let read = hub.read(cx);
                    let (&space, its) = read
                        .index
                        .spaces
                        .iter()
                        .find(|(_, its)| its.name == "Home")
                        .unwrap();
                    (space, its.thread_id, read.link.clone().unwrap())
                });

                let view = window
                    .update(cx, |_, _, cx| {
                        cx.new(|cx| {
                            let saved = json!({ "path": "shopping.md" });
                            let mut view =
                                FilesView::new(thread, space, hub.clone(), Some(&saved), cx);
                            view.shown(cx);
                            view
                        })
                    })
                    .unwrap();

                let current_bytes = |cx: &mut App| -> Option<Vec<u8>> {
                    view.update(cx, |view, _| match view.live.as_ref()?.now() {
                        Shows::Here { answer, .. } => match &*answer {
                            SpaceFiles::File { bytes, .. } => Some(bytes.0.clone()),
                            SpaceFiles::Folder { .. } => None,
                        },
                        _ => None,
                    })
                };

                until(cx, "initial shopping.md", |cx| {
                    current_bytes(cx)
                        .is_some_and(|b| b == b"# Shopping\n\n- Milk\n- Coffee\n")
                        .then_some(())
                })
                .await;
                cx.update(|cx| {
                    assert_eq!(
                        view.read(cx).reply_path().as_deref(),
                        Some("files/shopping.md"),
                        "Space file replies must prefix files/ so they cannot collide with Space docs"
                    );
                });
                window
                    .update(cx, |_, _, cx| {
                        view.update(cx, |view, cx| {
                            view.open_path_at("shopping.md".into(), Some((2, 4)), cx);
                            assert_eq!(view.current_path(), "shopping.md");
                            assert_eq!(view.target_lines(), Some((2, 4)));
                            view.scrolled_to_target = true;
                            view.open_path_at("shopping.md".into(), Some((2, 4)), cx);
                            assert!(
                                !view.scrolled_to_target,
                                "re-opening the same file and line range must re-scroll"
                            );
                        });
                    })
                    .unwrap();

                let put = link.tell(PutSpaceFile {
                    space,
                    path: "shopping.md".into(),
                    bytes: Bytes(b"# Shopping\n\n- Oat milk\n- Beans\n".to_vec()),
                });
                put.await.unwrap();
                let advance = link.tell(SendToSpace {
                    id: MessageId::made_at(meh_client::now_ms()),
                    space,
                    content: vec![Block::text("Updated shopping list")],
                    profile: None,
                    choice: None,
                    seen: None,
                    reply_to: None,
                });
                advance.await.unwrap();

                until(cx, "updated shopping.md without reopening", |cx| {
                    current_bytes(cx)
                        .is_some_and(|b| b == b"# Shopping\n\n- Oat milk\n- Beans\n")
                        .then_some(())
                })
                .await;

                let png1 = solid_png([255, 0, 0, 255]);
                let png2 = solid_png([0, 0, 255, 255]);
                assert_ne!(png1, png2);
                link.tell(PutSpaceFile {
                    space,
                    path: "space-icon.png".into(),
                    bytes: Bytes(png1.clone()),
                })
                .await
                .unwrap();

                window
                    .update(cx, |_, _, cx| {
                        view.update(cx, |view, cx| {
                            view.open_path_at("space-icon.png".into(), None, cx);
                        });
                    })
                    .unwrap();

                let first_picture = until(cx, "initial space-icon.png", |cx| {
                    window
                        .update(cx, |_, window, cx| {
                            view.update(cx, |view, cx| {
                                let _ = view.render_body(window, cx);
                                view.picture.clone()
                            })
                        })
                        .ok()
                        .flatten()
                })
                .await;
                assert_eq!(first_picture.1.bytes, png1);

                link.tell(PutSpaceFile {
                    space,
                    path: "space-icon.png".into(),
                    bytes: Bytes(png2.clone()),
                })
                .await
                .unwrap();
                link.tell(SendToSpace {
                    id: MessageId::made_at(meh_client::now_ms() + 1),
                    space,
                    content: vec![Block::text("Regenerated icon")],
                    profile: None,
                    choice: None,
                    seen: None,
                    reply_to: None,
                })
                .await
                .unwrap();

                let second_picture = until(cx, "updated space-icon.png without reopening", |cx| {
                    window
                        .update(cx, |_, window, cx| {
                            view.update(cx, |view, cx| {
                                let _ = view.render_body(window, cx);
                                view.picture
                                    .clone()
                                    .filter(|(sum, _)| *sum != first_picture.0)
                            })
                        })
                        .ok()
                        .flatten()
                })
                .await;
                assert_eq!(second_picture.1.bytes, png2);
                assert_ne!(
                    second_picture.1.id(),
                    first_picture.1.id(),
                    "overwritten image must allocate a new GPUI Image id"
                );

                window
                    .update(cx, |_, window, cx| {
                        view.update(cx, |view, cx| {
                            let _ = view.render_file(&png1, "", window, cx);
                            let after_empty_hash = view.picture.as_ref().unwrap();
                            assert_eq!(after_empty_hash.1.bytes, png1);
                            assert_eq!(after_empty_hash.0, sum_of(&png1));

                            view.path = "notes.md".into();
                            let reader = |view: &mut FilesView, cx: &mut Context<FilesView>| {
                                let _ = view.render_file(b"# Notes", "", window, cx);
                                view.markdown.as_ref().unwrap().reader.view.entity_id()
                            };
                            let before = reader(view, cx);
                            view.hidden(cx);
                            assert_eq!(
                                reader(view, cx),
                                before,
                                "another tab in between keeps where you were"
                            );
                        });
                    })
                    .unwrap();
            },
        );
    }
}
