use crate::ui::{
    self,
    rows::{Row, group},
};
use gpui_kit::*;

pub struct SwitchList {
    title: SharedString,
    on: usize,
    rows: Vec<Stateful<Div>>,
    total: usize,
    picker: Option<AnyElement>,
    search: Option<AnyElement>,
    empty: SharedString,
    footer: Option<AnyElement>,
}

impl SwitchList {
    pub fn new(title: impl Into<SharedString>, on: usize, total: usize) -> Self {
        Self {
            title: title.into(),
            on,
            total,
            rows: vec![],
            picker: None,
            search: None,
            empty: "Nothing here".into(),
            footer: None,
        }
    }

    pub fn picker(mut self, picker: impl IntoElement) -> Self {
        self.picker = Some(picker.into_any_element());
        self
    }

    pub fn search(mut self, search: Option<AnyElement>) -> Self {
        self.search = search;
        self
    }

    pub fn rows(mut self, rows: Vec<Stateful<Div>>) -> Self {
        self.rows = rows;
        self
    }

    pub fn empty(mut self, words: impl Into<SharedString>) -> Self {
        self.empty = words.into();
        self
    }

    pub fn footer(mut self, footer: Option<AnyElement>) -> Self {
        self.footer = footer;
        self
    }

    pub fn render(self, cx: &App) -> AnyElement {
        let count = (self.total > 0).then(|| {
            ui::quiet(format!("{} of {}", self.on, self.total), cx)
                .flex_none()
                .font_features(ui::even_digits())
        });
        let title = div()
            .text_size(ui::text::BODY)
            .line_height(relative(1.3))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.title);
        let named = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .child(title)
            .children(count);
        let heading = div()
            .min_h(px(28.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(named)
            .children(self.picker);
        let list = match self.rows.is_empty() {
            true => group([Row::new(self.empty).render(cx)]),
            false => group(self.rows),
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading)
            .children(self.search)
            .child(div().child(list).children(self.footer))
            .into_any_element()
    }
}
