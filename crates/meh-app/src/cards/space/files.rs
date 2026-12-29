use crate::{
    app_state::AppState,
    cards::CardEvent,
    panel::{AROUND, image_format, overview},
    theme::look,
    ui,
};
use gpui_kit::*;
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
use meh_proto::id::SpaceId;
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) fn entry_icon_and_size(entry: &SpaceEntry) -> (&'static str, String) {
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
    super::document::query_note(is)
}

pub(super) struct FilesView {
    space: SpaceId,
    hub: Entity<AppState>,
    path: String,
    live: Option<LiveQuery<GetSpaceFiles>>,
    picture: Option<(String, Arc<Image>)>,
    scroll: ScrollHandle,
}

impl EventEmitter<CardEvent> for FilesView {}

impl FilesView {
    pub(super) fn new(
        space: SpaceId,
        hub: Entity<AppState>,
        saved: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        cx.on_release(|view, cx| view.clear_picture(cx)).detach();
        let path = saved.and_then(|it| it.get("path")?.as_str());
        Self {
            space,
            hub,
            path: path.unwrap_or_default().to_owned(),
            live: None,
            picture: None,
            scroll: ScrollHandle::new(),
        }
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
    }

    pub(super) fn asks_again(&self) {
        if let Some(live) = &self.live {
            live.asks_again();
        }
    }

    pub(super) fn open_path(&mut self, path: String, cx: &mut Context<Self>) {
        if self.path == path && self.live.is_some() {
            return;
        }
        self.path = path;
        self.clear_picture(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        if self.live.is_some() {
            self.shown(cx);
        } else {
            cx.notify();
        }
    }

    fn goes_to(&mut self, path: String, cx: &mut Context<Self>) {
        self.path = path;
        self.clear_picture(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.shown(cx);
    }

    fn render_up(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let above = file_parent(&self.path)?.to_owned();
        let look = look(cx);
        Some(
            overview::line("space-files-up", "Back".to_owned(), cx)
                .items_center()
                .h(px(32.))
                .child(ui::icon("arrow-left").text_color(look.quiet))
                .child(overview::quietly(self.path.clone(), &look))
                .on_click(cx.listener(move |view, _, _, cx| view.goes_to(above.clone(), cx)))
                .into_any_element(),
        )
    }

    fn render_entry(&self, entry: &SpaceEntry, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let path = file_within(&self.path, &entry.name);
        let (icon, about) = entry_icon_and_size(entry);
        overview::line(
            SharedString::from(format!("space-file-{path}")),
            entry.name.clone(),
            cx,
        )
        .items_center()
        .h(px(32.))
        .child(ui::icon(icon).text_color(look.quiet))
        .child(overview::name(entry.name.clone()))
        .child(overview::quietly(about, &look))
        .child(overview::note(
            formatting::ago(entry.changed_ms, meh_client::now_ms()),
            &look,
        ))
        .on_click(cx.listener(move |view, _, _, cx| view.goes_to(path.clone(), cx)))
        .into_any_element()
    }

    fn render_file(&mut self, bytes: &[u8], hash: &str, cx: &mut Context<Self>) -> AnyElement {
        if let Some(format) = image_format(bytes) {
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
            Ok("") => ui::quiet("There's nothing in it", cx).into_any_element(),
            Ok(text) if !text.contains('\0') => ui::mono(text.to_owned())
                .whitespace_normal()
                .text_color(look(cx).text)
                .into_any_element(),
            _ => {
                let size = formatting::bytes(bytes.len() as u64);
                ui::quiet(format!("It can't be shown here. It's {size}."), cx).into_any_element()
            }
        }
    }

    pub(super) fn render_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = self.live.as_ref().map(LiveQuery::now);
        let mut lines = vec![];
        lines.extend(self.render_up(cx));
        let note = now.as_ref().and_then(|now| {
            let hub = self.hub.read(cx);
            files_note(&hub.index, self.space, hub.is_up_to_date(), now.is())
        });
        lines.extend(note.map(|note| ui::quiet(note, cx).into_any_element()));
        match &now {
            Some(Shows::Here { answer, .. }) => match &**answer {
                SpaceFiles::Folder { entries } if entries.is_empty() => {
                    self.clear_picture(cx);
                    let nothing = "Nothing is in it yet. Its agent keeps its files here.";
                    lines.push(ui::quiet(nothing, cx).into_any_element());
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
                    let file = self.render_file(&bytes.0, content_hash, cx);
                    lines.push(
                        div()
                            .px(px(overview::BESIDE_A_ROW))
                            .py(px(8.))
                            .child(file)
                            .into_any_element(),
                    );
                }
            },
            Some(Shows::NotYet { is_slow: true } | Shows::Before { is_slow: true, .. }) => {
                lines.push(ui::busy("Loading", cx));
            }
            _ => {}
        }
        let rows = div()
            .flex()
            .flex_col()
            .px(px(AROUND - overview::BESIDE_A_ROW))
            .pb(px(AROUND))
            .text_size(ui::CONTROL)
            .children(lines);
        ui::vertical_scroll("space-files", &self.scroll, rows)
            .size_full()
            .into_any_element()
    }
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
                let (space, link) = cx.update(|cx| {
                    let read = hub.read(cx);
                    let (&space, _) = read
                        .index
                        .spaces
                        .iter()
                        .find(|(_, its)| its.name == "Home")
                        .unwrap();
                    (space, read.link.clone().unwrap())
                });

                let view = window
                    .update(cx, |_, _, cx| {
                        cx.new(|cx| {
                            let saved = json!({ "path": "shopping.md" });
                            let mut view = FilesView::new(space, hub.clone(), Some(&saved), cx);
                            view.shown(cx);
                            view
                        })
                    })
                    .unwrap();

                let current_bytes = |cx: &mut App| -> Option<Vec<u8>> {
                    view.update(cx, |view, cx| {
                        let _ = view.render_body(cx);
                        match view.live.as_ref()?.now() {
                            Shows::Here { answer, .. } => match &*answer {
                                SpaceFiles::File { bytes, .. } => Some(bytes.0.clone()),
                                SpaceFiles::Folder { .. } => None,
                            },
                            _ => None,
                        }
                    })
                };

                until(cx, "initial shopping.md", |cx| {
                    current_bytes(cx)
                        .is_some_and(|b| b == b"# Shopping\n\n- Milk\n- Coffee\n")
                        .then_some(())
                })
                .await;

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
                            view.open_path("space-icon.png".into(), cx);
                        });
                    })
                    .unwrap();

                let first_picture = until(cx, "initial space-icon.png", |cx| {
                    view.update(cx, |view, cx| {
                        let _ = view.render_body(cx);
                        view.picture.clone()
                    })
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
                    view.update(cx, |view, cx| {
                        let _ = view.render_body(cx);
                        view.picture
                            .clone()
                            .filter(|(sum, _)| *sum != first_picture.0)
                    })
                })
                .await;
                assert_eq!(second_picture.1.bytes, png2);
                assert_ne!(
                    second_picture.1.id(),
                    first_picture.1.id(),
                    "overwritten image must allocate a new GPUI Image id"
                );

                window
                    .update(cx, |_, _, cx| {
                        view.update(cx, |view, cx| {
                            let _ = view.render_file(&png1, "", cx);
                            let after_empty_hash = view.picture.as_ref().unwrap();
                            assert_eq!(after_empty_hash.1.bytes, png1);
                            assert_eq!(after_empty_hash.0, sum_of(&png1));
                        });
                    })
                    .unwrap();
            },
        );
    }
}
