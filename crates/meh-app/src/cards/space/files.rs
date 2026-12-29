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
use meh_link::api::{
    Index,
    spaces::{GetSpaceFiles, SpaceEntry, SpaceFiles},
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

    pub(super) fn hidden(&mut self) {
        self.live = None;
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
        self.scroll.set_offset(point(px(0.), px(0.)));
        if self.live.is_some() {
            self.shown(cx);
        } else {
            cx.notify();
        }
    }

    fn goes_to(&mut self, path: String, cx: &mut Context<Self>) {
        self.path = path;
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

    fn render_file(&mut self, bytes: &[u8], hash: &str, cx: &App) -> AnyElement {
        if let Some(format) = image_format(bytes) {
            let is_here = self.picture.as_ref().is_some_and(|(sum, _)| sum == hash);
            if !is_here {
                let image = Arc::new(Image::from_bytes(format, bytes.to_vec()));
                self.picture = Some((hash.to_owned(), image));
            }
            let picture = self.picture.as_ref().map(|(_, image)| {
                img(ImageSource::Image(image.clone()))
                    .max_w_full()
                    .object_fit(ObjectFit::Contain)
            });
            return div().children(picture).into_any_element();
        }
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
                    let nothing = "Nothing is in it yet. Its agent keeps its files here.";
                    lines.push(ui::quiet(nothing, cx).into_any_element());
                }
                SpaceFiles::Folder { entries } => {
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
}
