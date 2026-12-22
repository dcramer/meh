use gpui_kit::{
    base::input::{InputBaseState, InputModeKind},
    *,
};

pub trait MiddleClick: InteractiveElement + Sized {
    #[cfg(target_os = "linux")]
    fn on_middle_click_paste(
        self,
        paste: impl Fn(ClipboardItem, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_mouse_down(MouseButton::Middle, move |event, window, cx| {
            if let Some(selected) = cx.read_from_primary() {
                cx.stop_propagation();
                paste(selected, event.position, window, cx);
            }
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn on_middle_click_paste(
        self,
        _: impl Fn(ClipboardItem, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self
    }

    fn pastes_into<M: InputModeKind>(self, field: &Entity<InputBaseState<M>>) -> Self {
        let field = field.clone();
        self.on_middle_click_paste(move |selected, at, window, cx| {
            field.update(cx, |field, cx| {
                point_at(field, at, window, cx);
                insert(field, &selected, window, cx);
            });
        })
    }
}

impl<E: InteractiveElement> MiddleClick for E {}

pub fn point_at<M: InputModeKind>(
    field: &mut InputBaseState<M>,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<InputBaseState<M>>,
) {
    let (offset, _) = field.index_for_mouse_position(at);
    field.set_selected_range(offset..offset, cx);
    field.focus(window, cx);
}

pub fn insert<M: InputModeKind>(
    field: &mut InputBaseState<M>,
    selected: &ClipboardItem,
    window: &mut Window,
    cx: &mut Context<InputBaseState<M>>,
) {
    let Some(text) = selected.text().filter(|_| field.is_editable()) else {
        return;
    };
    let text = match field.is_multi_line() {
        true => text,
        false => text.replace("\r\n", " ").replace(['\r', '\n'], " "),
    };
    field.replace(text, window, cx);
}
