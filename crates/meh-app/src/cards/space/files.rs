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
    query::{LiveQuery, Shows},
    spaces::{file_parent, file_within, files_in_order},
};
use meh_link::api::spaces::{GetSpaceFiles, SpaceEntry, SpaceFiles};
use meh_proto::id::SpaceId;
use serde_json::{Value, json};
use std::sync::Arc;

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
        let (icon, about) = match entry.is_folder {
            true => ("folder", String::new()),
            false => ("file-text", formatting::bytes(entry.bytes)),
        };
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
            let as_of = now.as_of().map(|when| format!("As of {when}."));
            as_of.or_else(|| now.here().and(now.why_not()))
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
            Some(Shows::Not { why }) => {
                lines.push(ui::quiet(why.clone(), cx).into_any_element());
            }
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
