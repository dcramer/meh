mod document;
mod files;

pub(crate) use self::files::entry_icon_and_size;
use self::{document::DocumentView, files::FilesView};
use super::{OpenCard, OpenCardArgs, RenderCardCtx, watch};
use crate::{panel::AROUND, shell::Shell, spaces::SpaceForm, ui};
use gpui_kit::*;
use meh_client::{
    spaces::{self, Document},
    tabs::SpacePanel,
};
use meh_proto::id::ThreadId;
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
        let document = |is, window: &mut Window, cx: &mut Context<Shell>| {
            let view =
                cx.new(|cx| DocumentView::new(is, thread, space, edit, hub.clone(), window, cx));
            (watch(&view, window, cx), View::Document(view))
        };
        let (watching, view) = match panel {
            SpacePanel::Brief => document(Document::Brief, window, cx),
            SpacePanel::Memory => document(Document::Memory, window, cx),
            SpacePanel::Files => {
                let initial = initial_at
                    .as_ref()
                    .and_then(|at| at.get("path")?.as_str())
                    .map(|path| serde_json::json!({ "path": path }));
                let view = cx
                    .new(|cx| FilesView::new(space, hub, initial.as_ref().or(saved.as_ref()), cx));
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
            View::Files(view) => view.update(cx, |view, _| view.hidden()),
            View::Settings { .. } => {}
        }
    }

    fn render(&mut self, _: &RenderCardCtx<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
        match &self.view {
            View::Document(view) => view.update(cx, |view, cx| view.render_body(window, cx)),
            View::Files(view) => view.update(cx, |view, cx| view.render_body(cx)),
            View::Settings { form, scroll } => {
                let form = div()
                    .max_w(px(560.))
                    .px(px(AROUND))
                    .pb(px(AROUND))
                    .child(form.clone());
                ui::vertical_scroll("space-settings", scroll, form)
                    .size_full()
                    .into_any_element()
            }
        }
    }

    fn open_at(&mut self, at: Value, window: &mut Window, cx: &mut App) {
        match &self.view {
            View::Document(view) => {
                if let Some(edit) = at.get("edit").and_then(Value::as_bool) {
                    view.update(cx, |view, cx| view.set_editing(edit, window, cx));
                }
            }
            View::Files(view) => {
                if let Some(path) = at.get("path").and_then(Value::as_str) {
                    view.update(cx, |view, cx| view.open_path(path.to_owned(), cx));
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
