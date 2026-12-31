mod document;
mod files;

use self::{
    document::{DocumentView, OpenMode},
    files::FilesView,
};
use super::{OpenCard, OpenCardArgs, RenderCardCtx, watch};
use crate::{panel::layout, shell::Shell, spaces::SpaceForm};
use gpui_kit::*;
use meh_client::{
    files as client_files,
    spaces::{self, Document},
    tabs::SpacePanel,
};
use meh_proto::{event::ReplyTo, id::ThreadId};
use serde_json::Value;

enum View {
    Document(Entity<DocumentView>),
    Files(Entity<FilesView>),
    Settings {
        form: Entity<SpaceForm>,
        scroll: ScrollHandle,
    },
}

pub(crate) struct SpaceCard {
    view: View,
    _watching: [Subscription; 2],
}

impl SpaceCard {
    pub(crate) fn open(
        thread: ThreadId,
        panel: SpacePanel,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Self> {
        let OpenCardArgs {
            hub,
            holes,
            spots,
            saved,
            initial_at,
            ..
        } = args;
        let index = &hub.read(cx).index;
        let (space, its) = spaces::of_thread(index, thread)?;
        let its = its.clone();
        let edit = initial_at
            .as_ref()
            .and_then(|at| at.get("edit")?.as_bool())
            .unwrap_or(false);
        let preview = initial_at
            .as_ref()
            .and_then(|at| at.get("preview")?.as_bool())
            .unwrap_or(false);
        let mode = if edit {
            OpenMode::Edit
        } else if preview {
            OpenMode::Preview
        } else {
            OpenMode::View
        };
        let document = |is, window: &mut Window, cx: &mut Context<Shell>| {
            let view =
                cx.new(|cx| DocumentView::new(is, thread, space, mode, hub.clone(), window, cx));
            (watch(&view, window, cx), View::Document(view))
        };
        let (watching, view) = match panel {
            SpacePanel::Brief => document(Document::Brief, window, cx),
            SpacePanel::Memory => document(Document::Memory, window, cx),
            SpacePanel::Files => {
                let initial = initial_at
                    .as_ref()
                    .filter(|at| at.get("path").and_then(Value::as_str).is_some())
                    .cloned();
                let view = cx.new(|cx| {
                    FilesView::new(thread, space, hub, initial.as_ref().or(saved.as_ref()), cx)
                });
                (watch(&view, window, cx), View::Files(view))
            }
            SpacePanel::Settings => {
                let form =
                    cx.new(|cx| SpaceForm::to_change(space, &its, (hub, spots, holes), window, cx));
                let scroll = ScrollHandle::new();
                (watch(&form, window, cx), View::Settings { form, scroll })
            }
        };
        Some(Self {
            view,
            _watching: watching,
        })
    }
}

impl OpenCard for SpaceCard {
    fn state(&self, cx: &App) -> Value {
        match &self.view {
            View::Files(view) => view.read(cx).saved_state(),
            View::Document(_) | View::Settings { .. } => Value::Null,
        }
    }

    fn shown(&mut self, _: &mut Window, cx: &mut App) {
        match &self.view {
            View::Document(view) => view.update(cx, DocumentView::shown),
            View::Files(view) => view.update(cx, FilesView::shown),
            View::Settings { .. } => {}
        }
    }

    fn hidden(&mut self, _: &mut Window, cx: &mut App) {
        match &self.view {
            View::Document(view) => view.update(cx, |view, _| view.hidden()),
            View::Files(view) => view.update(cx, FilesView::hidden),
            View::Settings { .. } => {}
        }
    }

    fn render(&mut self, ctx: &RenderCardCtx<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
        let host = ctx.host();
        match &self.view {
            View::Document(view) => view.update(cx, |view, cx| view.render_body(host, window, cx)),
            View::Files(view) => view.update(cx, |view, cx| view.render_body(host, window, cx)),
            View::Settings { form, scroll } => {
                layout::padded_scroll("space-settings", scroll, host, Some(px(560.)), form.clone())
            }
        }
    }

    fn ambient_reply(&self, cx: &App) -> Option<ReplyTo> {
        match &self.view {
            View::Document(view) => {
                let doc = view.read(cx);
                if !doc.has_content() {
                    return None;
                }
                let name = doc.file_name();
                Some(ReplyTo::open_file(name.to_owned(), name.to_owned()))
            }
            View::Files(view) => {
                let path = view.read(cx).reply_path()?;
                let name = client_files::name_of(&path);
                Some(ReplyTo::open_file(path, name))
            }
            View::Settings { .. } => None,
        }
    }

    fn open_at(&mut self, at: Value, window: &mut Window, cx: &mut App) {
        match &self.view {
            View::Document(view) => {
                if let Some(edit) = at.get("edit").and_then(Value::as_bool) {
                    view.update(cx, |view, cx| view.set_editing(edit, window, cx));
                }
                if let Some(preview) = at.get("preview").and_then(Value::as_bool) {
                    view.update(cx, |view, cx| view.set_preview(preview, cx));
                }
            }
            View::Files(view) => {
                if let Some(path) = at.get("path").and_then(Value::as_str) {
                    let lines = at
                        .get("line")
                        .and_then(Value::as_u64)
                        .filter(|&from| from > 0)
                        .map(|from| {
                            let from = from as u32;
                            let to = at
                                .get("to")
                                .and_then(Value::as_u64)
                                .map(|to| (to as u32).max(from))
                                .unwrap_or(from);
                            (from, to)
                        });
                    view.update(cx, |view, cx| view.open_path_at(path.to_owned(), lines, cx));
                }
            }
            View::Settings { .. } => {}
        }
    }

    fn reconnected(&mut self, _: &mut Window, cx: &mut App) {
        match &self.view {
            View::Document(view) => view.read(cx).asks_again(),
            View::Files(view) => view.read(cx).asks_again(),
            View::Settings { .. } => {}
        }
    }
}
