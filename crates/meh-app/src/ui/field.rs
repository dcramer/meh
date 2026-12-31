use super::{label, text};
use crate::{
    middle_click::MiddleClick as _,
    theme::{MONO, look},
    ui_inspector,
};
use gpui_kit::component::{
    Sizable as _, Size,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::*;

#[derive(IntoElement)]
pub struct Field {
    state: Entity<InputState>,
    input: Input,
}

pub fn input(state: &Entity<InputState>) -> Field {
    let input = Input::new(state).bordered(false).text_size(text::CONTROL);
    let state = state.clone();
    Field { state, input }
}

pub fn search_state<T: 'static>(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    cx.subscribe(&field, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    field
}

impl Field {
    pub fn aria_label(self, label: impl Into<SharedString>) -> Self {
        let input = self.input.aria_label(label);
        Self { input, ..self }
    }

    pub fn starts_with(self, its: impl IntoElement) -> Self {
        let input = self.input.prefix(its);
        Self { input, ..self }
    }

    pub fn ends_with(self, its: impl IntoElement) -> Self {
        let input = self.input.suffix(its);
        Self { input, ..self }
    }

    pub fn cleanable(self) -> Self {
        let input = self.input.cleanable(true);
        Self { input, ..self }
    }

    pub fn disabled(self, is: bool) -> Self {
        let input = self.input.disabled(is);
        Self { input, ..self }
    }

    pub fn large(self) -> Self {
        let input = self.input.with_size(Size::Large).text_size(text::BODY);
        Self { input, ..self }
    }

    pub fn code(self) -> Self {
        let input = self.input.font_family(MONO);
        Self { input, ..self }
    }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look(cx);
        let is_typed_in = self.state.focus_handle(cx).is_focused(window);
        let input = self.input.bg(match is_typed_in && look.dark {
            true => look.raise_3,
            false => look.raise_2,
        });
        div().w_full().pastes_into(&self.state).child(input)
    }
}

pub fn field(name: &'static str, state: &Entity<InputState>, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(label(name, cx))
        .child(ui_inspector::field(name, input(state).aria_label(name)))
        .into_any_element()
}
