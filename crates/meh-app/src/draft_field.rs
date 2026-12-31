use crate::app_state::AppState;
use gpui_kit::{
    component::input::{InputContent, InputState, TextareaState},
    *,
};
use meh_client::{compose, drafts::Of};
use std::ops::Range;

pub enum SendReady {
    Composing,
    Refreshed,
    Ready(String),
}

pub struct DraftTextarea {
    field: Entity<TextareaState>,
    shown: String,
    was_composing: bool,
}

impl DraftTextarea {
    pub fn new(field: Entity<TextareaState>) -> Self {
        Self {
            field,
            shown: String::new(),
            was_composing: false,
        }
    }

    pub fn field(&self) -> &Entity<TextareaState> {
        &self.field
    }

    pub fn value(&self, cx: &App) -> SharedString {
        self.field.read(cx).value()
    }

    pub fn is_composing(&self, cx: &App) -> bool {
        self.field.read(cx).is_composing()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.focus_handle(cx).is_focused(window)
    }

    pub fn note_composition(&mut self, cx: &App) -> bool {
        let is_composing = self.is_composing(cx);
        std::mem::replace(&mut self.was_composing, is_composing) && !is_composing
    }

    pub fn load(
        &mut self,
        text: String,
        selection: Range<usize>,
        format: impl FnOnce(String) -> InputContent,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.shown.clone_from(&text);
        self.field.update(cx, |field, cx| {
            field.set_value(format(text), window, cx);
            field.set_selected_range(selection, cx);
        });
    }

    pub fn set_text(
        &mut self,
        text: String,
        of: Option<&Of>,
        hub: &Entity<AppState>,
        format: impl FnOnce(String) -> InputContent,
        window: &mut Window,
        cx: &mut App,
    ) {
        let end = text.len();
        self.field.update(cx, |field, cx| {
            field.set_value(format(text), window, cx);
            field.set_selected_range(end..end, cx);
        });
        if let Some(of) = of {
            self.sync_to_draft(of, hub, cx);
        }
    }

    pub fn sync_to_draft(
        &mut self,
        of: &Of,
        hub: &Entity<AppState>,
        cx: &mut App,
    ) -> Option<String> {
        let field = self.field.read(cx);
        if field.is_composing() {
            return None;
        }
        let typed = field.value().to_string();
        let draft = hub.read(cx).drafts().text(of);
        let text = compose::catches_up(draft, &self.shown, &typed);
        let is_behind = text != typed;
        self.shown = typed;
        hub.update(cx, |hub, cx| {
            hub.types(of, &text, cx);
            if is_behind {
                cx.notify();
            }
        });
        Some(text)
    }

    pub fn sync_from_draft(
        &mut self,
        of: &Of,
        hub: &Entity<AppState>,
        format: impl FnOnce(String) -> InputContent,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let draft = hub.read(cx).drafts().text(of).to_owned();
        let (is_composing, typed) = {
            let field = self.field.read(cx);
            (field.is_composing(), field.value().to_string())
        };
        if draft == self.shown || is_composing {
            return false;
        }
        let text = if typed != self.shown {
            let merged = compose::catches_up(&draft, &self.shown, &typed);
            if merged != draft {
                hub.update(cx, |hub, cx| hub.types(of, &merged, cx));
            }
            merged
        } else {
            draft
        };
        self.shown.clone_from(&text);
        if text != typed {
            self.turns_to(text, format, window, cx);
        }
        true
    }

    pub fn prepare_send(
        &mut self,
        of: Option<&Of>,
        hub: &Entity<AppState>,
        format: impl FnOnce(String) -> InputContent,
        window: &mut Window,
        cx: &mut App,
    ) -> SendReady {
        if self.is_composing(cx) {
            return SendReady::Composing;
        }
        if let Some(of) = of {
            let typed = self.field.read(cx).value().to_string();
            let draft = hub.read(cx).drafts().text(of);
            if draft != self.shown && draft != typed {
                self.sync_from_draft(of, hub, format, window, cx);
                return SendReady::Refreshed;
            }
            if typed != self.shown {
                if draft == typed {
                    self.shown = typed;
                } else {
                    self.sync_to_draft(of, hub, cx);
                }
            }
        }
        SendReady::Ready(self.field.read(cx).value().trim().to_owned())
    }

    pub fn move_cursor_to_end(&self, cx: &mut App) {
        self.field.update(cx, |field, cx| {
            let end = field.value().len();
            field.set_selected_range(end..end, cx);
        });
    }

    fn turns_to(
        &self,
        text: String,
        format: impl FnOnce(String) -> InputContent,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.field.update(cx, |field, cx| {
            let (selected, before) = (field.selected_range(), field.value());
            let (start, end) = if text.ends_with(&*before) {
                let added = text.len() - before.len();
                (
                    text.floor_char_boundary(selected.start + added),
                    text.floor_char_boundary(selected.end + added),
                )
            } else if !before.trim_end().is_empty()
                && text.starts_with(before.trim_end())
                && text.len() > before.trim_end().len()
            {
                (text.len(), text.len())
            } else {
                (
                    text.floor_char_boundary(selected.start),
                    text.floor_char_boundary(selected.end),
                )
            };
            field.set_value(format(text), window, cx);
            field.set_selected_range(start..end, cx);
        });
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn shown(&self) -> &str {
        &self.shown
    }
}

pub fn sync_input_from_draft(
    field: &Entity<InputState>,
    of: &Of,
    hub: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) {
    let text = hub.read(cx).drafts().text(of).to_owned();
    field.update(cx, |field, cx| {
        if !field.is_composing() && *field.value() != *text {
            field.set_value(text, window, cx);
        }
    });
}

pub fn sync_input_to_draft(
    field: &Entity<InputState>,
    of: &Of,
    hub: &Entity<AppState>,
    cx: &mut App,
) {
    let state = field.read(cx);
    if !state.is_composing() {
        let text = state.value();
        hub.update(cx, |hub, cx| hub.types(of, &text, cx));
    }
}

pub fn input_text_for_submit(field: &Entity<InputState>, cx: &App) -> Option<SharedString> {
    let state = field.read(cx);
    (!state.is_composing()).then(|| state.value())
}
