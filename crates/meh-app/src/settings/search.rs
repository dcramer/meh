use crate::{shell::Shell, theme::look, ui, ui_inspector};
use gpui_kit::{component::input::InputState, *};
use meh_client::{filter_threshold::is_many, sidebar::Page};
use meh_link::thread_search::score;
use std::collections::BTreeMap;

pub type Searches = BTreeMap<&'static str, Entity<InputState>>;

#[derive(Default)]
pub struct Search {
    pub field: Option<AnyElement>,
    pub typed: String,
}

impl Search {
    pub fn is_on(&self) -> bool {
        !self.typed.is_empty()
    }

    pub fn finds(&self, name: &str, also: &[Option<&str>]) -> bool {
        self.score(name, also).is_some()
    }

    pub fn score(&self, name: &str, also: &[Option<&str>]) -> Option<u32> {
        let also: Vec<_> = also.iter().copied().flatten().collect();
        score(&self.typed, name, &also.join(" "))
    }
}

impl Shell {
    pub fn search_page(
        &mut self,
        page: Page,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Search {
        let words = format!("Search {}", page.name().to_lowercase());
        self.search_for(page.name(), words, count, window, cx)
    }

    pub fn search_for(
        &mut self,
        what: &'static str,
        words: impl Into<SharedString>,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Search {
        if !is_many(count) {
            return Search::default();
        }
        self.search_field(what, words.into(), false, window, cx)
    }

    pub(super) fn search_in_heading(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Search {
        let words = format!("Search {}", page.name().to_lowercase());
        self.search_field(page.name(), words.into(), true, window, cx)
    }

    pub(super) fn search_extensions(
        &mut self,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.search_in_heading(Page::Extensions, window, cx);
        if let Some(field) = self.fields.searches.get(Page::Extensions.name()) {
            let typed = typed.to_owned();
            field.update(cx, |field, cx| field.set_value(typed, window, cx));
        }
    }

    fn search_field(
        &mut self,
        what: &'static str,
        words: SharedString,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Search {
        let searches = &mut self.fields.searches;
        let field = searches.entry(what).or_insert_with(|| {
            let placeholder = if compact {
                "Search".into()
            } else {
                words.clone()
            };
            ui::search_state(placeholder, window, cx)
        });
        let input = ui::input(field).cleanable().aria_label(words.clone());
        let input = if compact {
            input.starts_with(ui::icon("search").size(px(14.)).text_color(look(cx).quiet))
        } else {
            input
        };
        Search {
            typed: field.read(cx).value().trim().to_owned(),
            field: Some(ui_inspector::field(words, input).into_any_element()),
        }
    }
}
